use crate::sys::macos::{
    epilogue::unwind_rule_from_epilogue_analysis, prologue::unwind_rule_from_prologue_analysis,
    unwind_rules::UnwindRuleAarch64,
};

pub fn unwind_rule_from_instruction_analysis(
    text_bytes: &[u8],
    pc_offset: usize,
) -> Option<UnwindRuleAarch64> {
    unwind_rule_from_prologue_analysis(text_bytes, pc_offset)
        .or_else(|| unwind_rule_from_epilogue_analysis(text_bytes, pc_offset))
}
