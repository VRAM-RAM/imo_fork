use crate::sys::macos::{epilogue::analyzer::EpilogueAnalyzer, unwind_rules::UnwindRuleAarch64};

mod analyzer;
mod instruction_type;

pub fn unwind_rule_from_epilogue_analysis(
    text_bytes: &[u8],
    pc_offset: usize,
) -> Option<UnwindRuleAarch64> {
    let mut analyzer = EpilogueAnalyzer::new();

    match analyzer.analyze(text_bytes, pc_offset) {
        Some(result) => {
            let sp_offset = u16::try_from(result.sp_offset).ok()?;
            let rule = match (
                result.fp_offset_from_initial_sp,
                result.lr_offset_from_initial_sp,
            ) {
                (None, None) if sp_offset == 0 => UnwindRuleAarch64::NoOp,

                (None, None) => UnwindRuleAarch64::OffsetSp { sp_offset },
                (None, Some(lr_offset)) => UnwindRuleAarch64::OffsetSpAndRestoreLr {
                    sp_offset,
                    lr_storage_offset_from_sp: i16::try_from(lr_offset).ok()?,
                },

                (Some(_), None) => return None,

                (Some(fp_offset), Some(lr_offset)) => {
                    UnwindRuleAarch64::OffsetSpAndRestoreFpAndLr {
                        sp_offset,
                        fp_storage_offset_from_sp: i16::try_from(fp_offset).ok()?,
                        lr_storage_offset_from_sp: i16::try_from(lr_offset).ok()?,
                    }
                }
            };

            Some(rule)
        }

        None => None,
    }
}
