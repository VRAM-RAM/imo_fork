use crate::sys::macos::{prologue::analyzer::PrologueAnalyzer, unwind_rules::UnwindRuleAarch64};

mod analyzer;
mod instruction_type;

pub fn unwind_rule_from_prologue_analysis(
    text_bytes: &[u8],
    pc_offset: usize,
) -> Option<UnwindRuleAarch64> {
    let (slice_from_start, slice_to_end) = text_bytes.split_at(pc_offset);
    let mut analyzer = PrologueAnalyzer::new();
    match analyzer.analyze(slice_from_start, slice_to_end) {
        Some(sp_offset) => {
            let sp_offset = u16::try_from(sp_offset).ok()?;
            if sp_offset == 0 {
                Some(UnwindRuleAarch64::NoOp)
            } else {
                Some(UnwindRuleAarch64::OffsetSp { sp_offset })
            }
        }

        None => None,
    }
}
