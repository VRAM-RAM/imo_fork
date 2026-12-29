use gimli::UnwindSection;

use crate::{
    session::DebugSession,
    sys::{
        os::syscalls,
        registers::VirtualRegisters,
    },
};

impl DebugSession {
    /// Get return address based on the provided register values
    /// Also updates the register values so it does not go out of state
    pub fn get_return_address(
        &self,
        regs: &mut VirtualRegisters,
        is_first_frame: bool,
    ) -> Option<u64> {
        let current_pc = regs.current_pc(self.base_address);

        #[cfg(target_os = "macos")]
        {
            #[cfg(target_arch = "x86_64")]
            {
                use macho_unwind_info::opcodes::OpcodeX86_64;

                match &self.unwind_info {
                    Some(info) => {
                        if let Ok(Some(func)) = info.lookup(current_pc as u32) {
                            match OpcodeX86_64::parse(func.opcode) {
                                OpcodeX86_64::FrameBased {
                                    stack_offset_in_bytes,
                                    saved_regs,
                                } => {
                                    let read_address = |process_handle: u32, addr: u64| {
                                        syscalls::peek_data(process_handle, addr)
                                            .map(|val| val as u64)
                                            .unwrap()
                                    };

                                    // Read the current instruction the being executed
                                    // RIP points to the next instuction so rip - 1 is needed to get
                                    // current instuction
                                    let instruction = read_address(
                                        self.process_handle,
                                        regs.instruction_pointer - 1,
                                    );

                                    let bytes: [u8; 8] = instruction.to_le_bytes();

                                    // Inspect to see if the program is currently within a function
                                    // prologue
                                    match (bytes[0], bytes[1], bytes[2], bytes[3]) {
                                        // The pushq instruction has not run yet. The stack pointer
                                        // points to the return address
                                        (0x00, 0x55, 0x48, 0x89) | (0x90, 0x55, 0x48, 0x89) => {
                                            regs.instruction_pointer = read_address(
                                                self.process_handle,
                                                regs.stack_pointer,
                                            );
                                        }
                                        // The return address has been allocated but the base
                                        // pointer has not been set up
                                        // Read the stack pointer from the address it was allocated
                                        // to
                                        //
                                        // Corresponds to
                                        //      push rbp
                                        //      mov rbp, rsp
                                        (0x55, 0x48, 0x89, 0xE5) => {
                                            regs.instruction_pointer = read_address(
                                                self.process_handle,
                                                regs.stack_pointer + 8,
                                            );
                                        }
                                        // Not within the prologue. Normal execution
                                        _ => {
                                            let cfa = regs.base_pointer + 16;
                                            let return_address = regs.base_pointer + 8;
                                            let base_pointer = regs.base_pointer;

                                            regs.stack_pointer = cfa;
                                            regs.instruction_pointer =
                                                read_address(self.process_handle, return_address);
                                            regs.base_pointer =
                                                read_address(self.process_handle, base_pointer);
                                        }
                                    }

                                    return Some(regs.instruction_pointer);
                                }

                                // DWARF falls back to the cached __eh_frame section
                                OpcodeX86_64::Dwarf { .. } => {}

                                _ => todo!(),
                            }
                        }
                    }

                    None => unreachable!(),
                }
            }

            #[cfg(target_arch = "aarch64")]
            {
                if let Some(ra) =
                    self.try_get_return_address_aarch64(regs, current_pc, is_first_frame)
                {
                    return Some(ra);
                }
            }
        }

        let eh_frame = self.get_unwind_table();

        let base_addresses = &self.metadata.base_addresses;

        if let Ok(fde) =
            eh_frame.fde_for_address(base_addresses, current_pc, |sections, bases, offset| {
                sections.cie_from_offset(bases, offset)
            })
        {
            let mut ctx = gimli::UnwindContext::new();
            let mut table = fde.rows(&eh_frame, base_addresses, &mut ctx).ok()?;

            let ra_register = fde.cie().return_address_register();
            while let Some(row) = table.next_row().ok()? {
                let cfa_address = match row.cfa() {
                    gimli::CfaRule::RegisterAndOffset { register, offset } => {
                        let reg_value = self.get_register_value(*register, &regs)?;
                        (reg_value as i64 + offset) as u64
                    }
                    gimli::CfaRule::Expression(_) => todo!(),
                };

                if row.contains(current_pc) {
                    regs.stack_pointer = cfa_address;

                    #[cfg(target_os = "macos")]
                    {
                        let base_pointer = cfa_address - 16;
                        regs.base_pointer = syscalls::peek_data(self.process_handle, base_pointer)
                            .map(|bp| bp as u64)
                            .ok()?;
                    }

                    if let Some(ra_rule) = row.register(ra_register) {
                        let return_address = match ra_rule {
                            gimli::RegisterRule::Offset(offset) => {
                                let ra_storage_address = (cfa_address as i64 + offset) as u64;

                                let return_address =
                                    syscalls::peek_data(self.process_handle, ra_storage_address)
                                        .ok()? as u64;
                                Some(return_address)
                            }

                            gimli::RegisterRule::Register(saved_reg) => {
                                let return_address = self.get_register_value(saved_reg, &regs)?;
                                Some(return_address)
                            }
                            _ => todo!(),
                        };

                        if let Some(addr) = return_address {
                            regs.instruction_pointer = addr;
                        }

                        return return_address;
                    }
                }
            }
        }

        None
    }

    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    fn try_get_return_address_aarch64(
        &self,
        regs: &mut VirtualRegisters,
        current_pc: u64,
        is_first_frame: bool,
    ) -> Option<u64> {
        use crate::sys;
        use crate::sys::macos::unwind_rules::UnwindRuleAarch64;
        use macho_unwind_info::opcodes::OpcodeArm64;

        let read_address = |addr: u64| -> Option<u64> {
            syscalls::peek_data(self.process_handle, addr)
                .ok()
                .map(|value| value as u64)
        };

        if is_first_frame
            && let Some((text_bytes, pc_offset)) = self.text_bytes_at(current_pc)
            && let Some(rule) =
                sys::macos::instruction_analysis::unwind_rule_from_instruction_analysis(
                    text_bytes,
                    pc_offset,
                )
        {
            match rule {
                UnwindRuleAarch64::NoOp => {
                    let return_address = regs.link_register;
                    regs.instruction_pointer = return_address;
                    return Some(return_address);
                }

                UnwindRuleAarch64::OffsetSp { sp_offset } => {
                    let new_sp = regs.stack_pointer.checked_add(u64::from(sp_offset))?;
                    let return_address = regs.link_register;
                    regs.stack_pointer = new_sp;
                    regs.instruction_pointer = return_address;
                    return Some(return_address);
                }

                UnwindRuleAarch64::OffsetSpAndRestoreLr {
                    sp_offset,
                    lr_storage_offset_from_sp,
                } => {
                    let old_sp = regs.stack_pointer;
                    let lr_location =
                        old_sp.checked_add_signed(i64::from(lr_storage_offset_from_sp))?;
                    let new_lr = read_address(lr_location)?;
                    let new_sp = old_sp.checked_add(u64::from(sp_offset))?;

                    regs.stack_pointer = new_sp;
                    regs.link_register = new_lr;
                    regs.instruction_pointer = new_lr;
                    return Some(new_lr);
                }

                UnwindRuleAarch64::OffsetSpAndRestoreFpAndLr {
                    sp_offset,
                    fp_storage_offset_from_sp,
                    lr_storage_offset_from_sp,
                } => {
                    let old_sp = regs.stack_pointer;
                    let fp_location =
                        old_sp.checked_add_signed(i64::from(fp_storage_offset_from_sp))?;
                    let lr_location =
                        old_sp.checked_add_signed(i64::from(lr_storage_offset_from_sp))?;
                    let new_fp = read_address(fp_location)?;
                    let new_lr = read_address(lr_location)?;
                    let new_sp = old_sp.checked_add(u64::from(sp_offset))?;

                    regs.stack_pointer = new_sp;
                    regs.base_pointer = new_fp;
                    regs.link_register = new_lr;
                    regs.instruction_pointer = new_lr;
                    return Some(new_lr);
                }

                UnwindRuleAarch64::UseFramePointer => {
                    let fp = regs.base_pointer;
                    if fp == 0 {
                        return None;
                    }
                    let new_sp = fp.checked_add(16)?;
                    if new_sp <= regs.stack_pointer {
                        return None;
                    }
                    let new_fp = read_address(fp)?;
                    let new_lr = read_address(fp.checked_add(8)?)?;

                    regs.stack_pointer = new_sp;
                    regs.base_pointer = new_fp;
                    regs.link_register = new_lr;
                    regs.instruction_pointer = new_lr;
                    return Some(new_lr);
                }
            }
        }

        match &self.unwind_info {
            Some(info) => {
                if let Ok(Some(func)) = info.lookup(current_pc as u32) {
                    match OpcodeArm64::parse(func.opcode) {
                        OpcodeArm64::FrameBased { .. } => {
                            let fp = regs.base_pointer;
                            if fp == 0 {
                                return None;
                            }
                            let new_sp = fp.checked_add(16)?;
                            if new_sp <= regs.stack_pointer {
                                return None;
                            }
                            let new_fp = read_address(fp)?;
                            let new_lr = read_address(fp.checked_add(8)?)?;

                            regs.stack_pointer = new_sp;
                            regs.base_pointer = new_fp;
                            regs.link_register = new_lr;
                            regs.instruction_pointer = new_lr;
                            return Some(new_lr);
                        }

                        OpcodeArm64::Frameless {
                            stack_size_in_bytes,
                        } if is_first_frame => {
                            // A frameless function returns via x30. For caller frames
                            // the saved return address is not known from the opcode alone.
                            let return_address = regs.link_register;
                            let new_sp = regs
                                .stack_pointer
                                .checked_add(u64::from(stack_size_in_bytes))?;

                            regs.stack_pointer = new_sp;
                            regs.instruction_pointer = return_address;
                            return Some(return_address);
                        }

                        OpcodeArm64::Frameless { .. }
                        | OpcodeArm64::Null
                        | OpcodeArm64::UnrecognizedKind(_)
                        | OpcodeArm64::Dwarf { .. } => {}
                    }
                }
            }

            None => unreachable!(),
        }

        None
    }
}
