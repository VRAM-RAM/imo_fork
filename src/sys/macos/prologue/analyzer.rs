use crate::sys::macos::prologue::instruction_type::PrologueInstructionType;

pub(super) struct PrologueAnalyzer {
    sp_offset: i32,
}

impl PrologueAnalyzer {
    pub fn new() -> Self {
        Self { sp_offset: 0 }
    }

    pub fn analyze(&mut self, slice_from_start: &[u8], slice_to_end: &[u8]) -> Option<i32> {
        // We can't convert the slice into instructions, so we return
        if slice_to_end.len() < 4 {
            return None;
        }

        let next_instruction = u32::from_le_bytes([
            slice_to_end[0],
            slice_to_end[1],
            slice_to_end[2],
            slice_to_end[3],
        ]);

        let next_instruction_type = Self::analyze_prologue_instruction_type(next_instruction);

        if next_instruction_type.is_not_expected() {
            return None;
        }

        let (chunks, _) = slice_from_start.as_chunks::<4>();

        let instructions = chunks
            .into_iter()
            .map(|chunk| u32::from_le_bytes(*chunk))
            .rev();

        for instruction in instructions {
            if !self.is_backward_instruction_valid(instruction) {
                break;
            }
        }

        if next_instruction_type
            == PrologueInstructionType::CouldBePartOfPrologueIfThereIsAlsoAStackPointerSub
            && self.sp_offset == 0
        {
            return None;
        }

        Some(self.sp_offset)
    }

    /// Check if the instruction indicates that we're likely in a prologue.
    pub fn analyze_prologue_instruction_type(word: u32) -> PrologueInstructionType {
        // Detect pacibsp (verify stack pointer authentication) and `mov x29, sp`.
        if word == 0xd503237f || word == 0x910003fd {
            return PrologueInstructionType::VeryLikelyPartOfPrologue;
        }

        let bits_22_to_32 = word >> 22;

        // Detect stores of register pairs to the stack.
        if bits_22_to_32 & 0b1011111001 == 0b1010100000 {
            let writeback_bits = bits_22_to_32 & 0b110;
            let reference_reg = ((word >> 5) & 0b11111) as u16;
            if writeback_bits == 0b000 || reference_reg != 31 {
                return PrologueInstructionType::NotExpectedInPrologue;
            }

            // We are storing a register pair to the stack. This is something that
            // can happen in a prologue but it can also happen in the body of a
            // function.
            if writeback_bits == 0b100 {
                // No writeback.
                return PrologueInstructionType::CouldBePartOfPrologueIfThereIsAlsoAStackPointerSub;
            }

            return PrologueInstructionType::VeryLikelyPartOfPrologue;
        }

        // Detect sub instructions operating on the stack pointer.
        // Detect `add fp, sp, #0xXX` instructions
        if bits_22_to_32 & 0b1011111110 == 0b1001000100 {
            // Section C3.4, Data processing - immediate
            // unsigned add / sub imm, size class X (8 bytes)
            let result_reg = (word & 0b11111) as u16;
            let input_reg = ((word >> 5) & 0b11111) as u16;
            let is_sub = ((word >> 30) & 0b1) == 0b1;
            let expected_result_reg = if is_sub { 31 } else { 29 };
            if input_reg != 31 || result_reg != expected_result_reg {
                return PrologueInstructionType::NotExpectedInPrologue;
            }

            return PrologueInstructionType::VeryLikelyPartOfPrologue;
        }

        PrologueInstructionType::NotExpectedInPrologue
    }

    /// Step backwards over one (already executed) instruction.
    pub fn is_backward_instruction_valid(&mut self, word: u32) -> bool {
        // Detect pacibsp (verify stack pointer authentication)
        if word == 0xd503237f {
            return true;
        }

        // Detect stores of register pairs to the stack.
        if (word >> 22) & 0b1011111001 == 0b1010100000 {
            // Section C3.3, Loads and stores.
            // but only those that are commonly seen in prologues / prologues (bits 29 and 31 are set)
            let writeback_bits = (word >> 23) & 0b11;
            if writeback_bits == 0b00 {
                // Not 64-bit load/store.
                return false;
            }

            let reference_reg = ((word >> 5) & 0b11111) as u16;

            if reference_reg != 31 {
                return false;
            }

            let is_preindexed_writeback = writeback_bits == 0b11;
            let is_postindexed_writeback = writeback_bits == 0b01;

            // Post-indexed stores are valid AArch64 instructions, but are not
            // considered conventional stack-frame allocation instructions in prologues.
            // I prefer not rejecting them.
            if is_preindexed_writeback || is_postindexed_writeback {
                let imm7 = (((((word >> 15) & 0b1111111) as i16) << 9) >> 6) as i32;
                self.sp_offset -= imm7; // - to undo the instruction
            }

            return true;
        }

        // Detect sub instructions operating on the stack pointer.
        if (word >> 23) & 0b111111111 == 0b110100010 {
            // Section C3.4, Data processing - immediate
            // unsigned sub imm, size class X (8 bytes)
            let result_reg = (word & 0b11111) as u16;
            let input_reg = ((word >> 5) & 0b11111) as u16;

            if result_reg != 31 || input_reg != 31 {
                return false;
            }
            let mut imm12 = ((word >> 10) & 0b111111111111) as i32;
            let shift_immediate_by_12 = ((word >> 22) & 0b1) == 0b1;
            if shift_immediate_by_12 {
                imm12 <<= 12
            }
            self.sp_offset += imm12; // + to undo the sub instruction

            return true;
        }

        false
    }
}
