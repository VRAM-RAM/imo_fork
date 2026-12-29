use crate::sys::macos::epilogue::instruction_type::EpilogueInstructionType;

pub(super) struct EpilogueAnalyzer {
    sp_offset: i32,
    fp_offset_from_initial_sp: Option<i32>,
    lr_offset_from_initial_sp: Option<i32>,
}

pub(super) struct EpilogueAnalyzeResult {
    pub sp_offset: i32,
    pub fp_offset_from_initial_sp: Option<i32>,
    pub lr_offset_from_initial_sp: Option<i32>,
}

enum EpilogueStepResult {
    NeedMore,
    FoundBodyInstruction,
    FoundReturn,
    FoundTailCall,
    CouldBeAuthTailCall,
}

impl EpilogueAnalyzeResult {
    pub fn empty() -> Self {
        Self {
            sp_offset: 0,
            fp_offset_from_initial_sp: None,
            lr_offset_from_initial_sp: None,
        }
    }
}

impl EpilogueAnalyzer {
    pub fn new() -> Self {
        Self {
            sp_offset: 0,
            fp_offset_from_initial_sp: None,
            lr_offset_from_initial_sp: None,
        }
    }

    pub fn analyze(
        &mut self,
        function_bytes: &[u8],
        pc_offset: usize,
    ) -> Option<EpilogueAnalyzeResult> {
        let mut bytes = &function_bytes[pc_offset..];

        if bytes.len() < 4 {
            return None;
        }

        let mut word = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);

        bytes = &bytes[4..];

        match Self::analyze_instruction(word) {
            EpilogueInstructionType::CouldBePartOfAuthTailCall {
                offset_of_expected_autibsp,
            } => {
                if pc_offset >= offset_of_expected_autibsp as usize {
                    let auth_tail_call_bytes =
                        &function_bytes[pc_offset - offset_of_expected_autibsp as usize..];

                    if auth_tail_call_bytes[0..4] == [0xff, 0x23, 0x03, 0xd5]
                        && Self::is_auth_tail_call(&auth_tail_call_bytes[4..])
                    {
                        return Some(EpilogueAnalyzeResult::empty());
                    }
                }
            }

            EpilogueInstructionType::VeryLikelyPartOfEpilogue => {}

            EpilogueInstructionType::NotExpectedInEpilogue => {
                return None;
            }

            EpilogueInstructionType::CouldBeTailCall {
                offset_of_expected_autibsp,
            } => {
                if pc_offset >= offset_of_expected_autibsp as usize {
                    let auth_tail_call_bytes =
                        &function_bytes[pc_offset - offset_of_expected_autibsp as usize..];

                    if auth_tail_call_bytes[0..4] == [0xff, 0x23, 0x03, 0xd5]
                        && Self::is_auth_tail_call(&auth_tail_call_bytes[4..])
                    {
                        return Some(EpilogueAnalyzeResult::empty());
                    }
                }

                if pc_offset >= 4 {
                    let prev_b = &function_bytes[pc_offset - 4..pc_offset];
                    let prev_word =
                        u32::from_le_bytes([prev_b[0], prev_b[1], prev_b[2], prev_b[3]]);

                    if Self::instruction_adjusts_stack_pointer(prev_word) {
                        return Some(EpilogueAnalyzeResult::empty());
                    }
                }

                return None;
            }
        }

        loop {
            match self.step_instruction(word) {
                EpilogueStepResult::NeedMore => {
                    if bytes.len() < 4 {
                        return None;
                    }

                    word = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
                    bytes = &bytes[4..];

                    continue;
                }

                EpilogueStepResult::FoundBodyInstruction => {
                    return None;
                }

                EpilogueStepResult::FoundReturn | EpilogueStepResult::FoundTailCall => {}

                EpilogueStepResult::CouldBeAuthTailCall => {
                    if !Self::is_auth_tail_call(bytes) {
                        return None;
                    }
                }
            }

            return Some(EpilogueAnalyzeResult {
                sp_offset: self.sp_offset,
                fp_offset_from_initial_sp: self.fp_offset_from_initial_sp,
                lr_offset_from_initial_sp: self.lr_offset_from_initial_sp,
            });
        }
    }

    fn instruction_adjusts_stack_pointer(word: u32) -> bool {
        // Detect load from sp-relative offset with writeback.
        if (word >> 22) & 0b1011111011 == 0b1010100011 && (word >> 5) & 0b11111 == 31 {
            return true;
        }
        // Detect sub sp, sp, 0xXXXX
        if (word >> 23) & 0b111111111 == 0b100100010
            && word & 0b11111 == 31
            && (word >> 5) & 0b11111 == 31
        {
            return true;
        }
        false
    }

    fn is_auth_tail_call(bytes_after_autibsp: &[u8]) -> bool {
        // libsystem_malloc.dylib contains over a hundred of these.
        // At the end of the function, after restoring the registers from the stack,
        // there's an autibsp instruction, followed by some check (not sure what it
        // does), and then a tail call. These instructions should all be counted as
        // part of the epilogue; returning at this point is just "follow lr" instead
        // of "use the frame pointer".
        //
        // 180139058 ff 23 03 d5      autibsp
        //
        // 18013905c d0 07 1e ca      eor        x16, lr, lr, lsl #1
        // 180139060 50 00 f0 b6      tbz        x16, 0x3e, $+0x8
        // 180139064 20 8e 38 d4      brk        #0xc471              ; "breakpoint trap"
        //
        // and then a tail call, of one of these forms:
        //
        // 180139068 13 00 00 14      b          some_outside_function
        //
        // 18013a364 f0 36 88 d2      mov        x16, #0xXXXX
        // 18013a368 70 08 1f d7      braa       xX, x16
        //

        if bytes_after_autibsp.len() < 16 {
            return false;
        }
        let eor_tbz_brk = &bytes_after_autibsp[..12];
        if eor_tbz_brk
            != [
                0xd0, 0x07, 0x1e, 0xca, 0x50, 0x00, 0xf0, 0xb6, 0x20, 0x8e, 0x38, 0xd4,
            ]
        {
            return false;
        }

        let first_tail_call_instruction_opcode = u32::from_le_bytes([
            bytes_after_autibsp[12],
            bytes_after_autibsp[13],
            bytes_after_autibsp[14],
            bytes_after_autibsp[15],
        ]);
        let bits_26_to_32 = first_tail_call_instruction_opcode >> 26;
        if bits_26_to_32 == 0b000101 {
            // This is a `b` instruction. We've found the tail call.
            return true;
        }

        // If we get here, it's either not a recognized instruction sequence,
        // or the tail call is of the form `mov x16, #0xXXXX`, `braa xX, x16`.
        if bytes_after_autibsp.len() < 20 {
            return false;
        }

        let bits_23_to_32 = first_tail_call_instruction_opcode >> 23;
        let is_64_mov = (bits_23_to_32 & 0b111000111) == 0b110000101;
        let result_reg = first_tail_call_instruction_opcode & 0b11111;
        if !is_64_mov || result_reg != 16 {
            return false;
        }

        let braa_opcode = u32::from_le_bytes([
            bytes_after_autibsp[16],
            bytes_after_autibsp[17],
            bytes_after_autibsp[18],
            bytes_after_autibsp[19],
        ]);
        (braa_opcode & 0xff_ff_fc_00) == 0xd7_1f_08_00 && (braa_opcode & 0b11111) == 16
    }

    pub fn analyze_instruction(word: u32) -> EpilogueInstructionType {
        // Detect ret and retab
        if word == 0xd65f03c0 || word == 0xd65f0fff {
            return EpilogueInstructionType::VeryLikelyPartOfEpilogue;
        }

        // Detect autibsp
        if word == 0xd50323ff {
            return EpilogueInstructionType::CouldBePartOfAuthTailCall {
                offset_of_expected_autibsp: 0,
            };
        }

        // Detect `eor x16, lr, lr, lsl #1`
        if word == 0xca1e07d0 {
            return EpilogueInstructionType::CouldBePartOfAuthTailCall {
                offset_of_expected_autibsp: 4,
            };
        }

        // Detect `tbz x16, 0x3e, $+0x8`
        if word == 0xb6f00050 {
            return EpilogueInstructionType::CouldBePartOfAuthTailCall {
                offset_of_expected_autibsp: 8,
            };
        }

        // Detect `brk #0xc471`
        if word == 0xd4388e20 {
            return EpilogueInstructionType::CouldBePartOfAuthTailCall {
                offset_of_expected_autibsp: 12,
            };
        }

        // Detect `b` and `br xX`
        if (word >> 26) == 0b000101 || word & 0xff_ff_fc_1f == 0xd6_1f_00_00 {
            // This could be a branch with a target inside this function, or
            // a tail call outside of this function.
            return EpilogueInstructionType::CouldBeTailCall {
                offset_of_expected_autibsp: 16,
            };
        }

        // Detect `mov x16, #0xXXXX`
        if (word >> 23) & 0b111000111 == 0b110000101 && word & 0b11111 == 16 {
            return EpilogueInstructionType::CouldBePartOfAuthTailCall {
                offset_of_expected_autibsp: 16,
            };
        }

        // Detect `braa xX, x16`
        if word & 0xff_ff_fc_00 == 0xd7_1f_08_00 && word & 0b11111 == 16 {
            return EpilogueInstructionType::CouldBePartOfAuthTailCall {
                offset_of_expected_autibsp: 20,
            };
        }

        if (word >> 22) & 0b1011111001 == 0b1010100001 {
            // Section C3.3, Loads and stores.
            // but only loads that are commonly seen in prologues / epilogues (bits 29 and 31 are set)
            let writeback_bits = (word >> 23) & 0b11;

            if writeback_bits == 0b00 {
                // Not 64-bit load.
                return EpilogueInstructionType::NotExpectedInEpilogue;
            }

            let reference_reg = ((word >> 5) & 0b11111) as u16;

            if reference_reg != 31 {
                return EpilogueInstructionType::NotExpectedInEpilogue;
            }

            return EpilogueInstructionType::VeryLikelyPartOfEpilogue;
        }

        if (word >> 23) & 0b111111111 == 0b100100010 {
            // Section C3.4, Data processing - immediate
            // unsigned add imm, size class X (8 bytes)
            let result_reg = (word & 0b11111) as u16;
            let input_reg = ((word >> 5) & 0b11111) as u16;
            if result_reg != 31 || input_reg != 31 {
                return EpilogueInstructionType::NotExpectedInEpilogue;
            }

            return EpilogueInstructionType::VeryLikelyPartOfEpilogue;
        }

        EpilogueInstructionType::NotExpectedInEpilogue
    }

    fn step_instruction(&mut self, word: u32) -> EpilogueStepResult {
        // Detect ret and retab
        if word == 0xd65f03c0 || word == 0xd65f0fff {
            return EpilogueStepResult::FoundReturn;
        }
        // Detect autibsp
        if word == 0xd50323ff {
            return EpilogueStepResult::CouldBeAuthTailCall;
        }
        // Detect b
        if (word >> 26) == 0b000101 {
            // This could be a branch with a target inside this function, or
            // a tail call outside of this function.
            // Let's use the following heuristic: If this instruction is followed
            // by valid epilogue instructions which adjusted the stack pointer, then
            // we treat it as a tail call.
            if self.sp_offset != 0 {
                return EpilogueStepResult::FoundTailCall;
            }
            return EpilogueStepResult::FoundBodyInstruction;
        }
        if (word >> 22) & 0b1011111001 == 0b1010100001 {
            // Section C3.3, Loads and stores.
            // but only those that are commonly seen in prologues / epilogues (bits 29 and 31 are set)
            let writeback_bits = (word >> 23) & 0b11;
            if writeback_bits == 0b00 {
                // Not 64-bit load/store.
                return EpilogueStepResult::FoundBodyInstruction;
            }
            let reference_reg = ((word >> 5) & 0b11111) as u16;
            if reference_reg != 31 {
                return EpilogueStepResult::FoundBodyInstruction;
            }
            let is_preindexed_writeback = writeback_bits == 0b11; // TODO: are there preindexed loads? What do they mean?
            let is_postindexed_writeback = writeback_bits == 0b01;
            let imm7 = (((((word >> 15) & 0b1111111) as i16) << 9) >> 6) as i32;
            let reg_loc = if is_postindexed_writeback {
                self.sp_offset
            } else {
                self.sp_offset + imm7
            };
            let pair_reg_1 = (word & 0b11111) as u16;
            if pair_reg_1 == 29 {
                self.fp_offset_from_initial_sp = Some(reg_loc);
            } else if pair_reg_1 == 30 {
                self.lr_offset_from_initial_sp = Some(reg_loc);
            }
            let pair_reg_2 = ((word >> 10) & 0b11111) as u16;
            if pair_reg_2 == 29 {
                self.fp_offset_from_initial_sp = Some(reg_loc + 8);
            } else if pair_reg_2 == 30 {
                self.lr_offset_from_initial_sp = Some(reg_loc + 8);
            }
            if is_preindexed_writeback || is_postindexed_writeback {
                self.sp_offset += imm7;
            }
            return EpilogueStepResult::NeedMore;
        }
        if (word >> 23) & 0b111111111 == 0b100100010 {
            // Section C3.4, Data processing - immediate
            // unsigned add imm, size class X (8 bytes)
            let result_reg = (word & 0b11111) as u16;
            let input_reg = ((word >> 5) & 0b11111) as u16;
            if result_reg != 31 || input_reg != 31 {
                return EpilogueStepResult::FoundBodyInstruction;
            }
            let mut imm12 = ((word >> 10) & 0b111111111111) as i32;
            let shift_immediate_by_12 = ((word >> 22) & 0b1) == 0b1;
            if shift_immediate_by_12 {
                imm12 <<= 12
            }
            self.sp_offset += imm12;
            return EpilogueStepResult::NeedMore;
        }
        return EpilogueStepResult::FoundBodyInstruction;
    }
}
