#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnwindRuleAarch64 {
    /// (sp, fp, lr) = (sp, fp, lr); next pc = lr. First frame only.
    NoOp,

    /// (sp, fp, lr) = (sp + x, fp, lr); next pc = lr. First frame only.
    OffsetSp { sp_offset: u16 },

    /// (sp, fp, lr) = (sp + x, fp, *(sp + 8y)); next pc = restored lr.
    OffsetSpAndRestoreLr {
        sp_offset: u16,
        lr_storage_offset_from_sp: i16,
    },

    /// (sp, fp, lr) = (sp + x, *(sp + y), *(sp + z)); next pc = restored lr.
    OffsetSpAndRestoreFpAndLr {
        sp_offset: u16,
        fp_storage_offset_from_sp: i16,
        lr_storage_offset_from_sp: i16,
    },

    /// (sp, fp, lr) = (fp + 16, *fp, *(fp + 8)); next pc = restored lr.
    UseFramePointer,
}
