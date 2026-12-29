#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum PrologueInstructionType {
    NotExpectedInPrologue,
    CouldBePartOfPrologueIfThereIsAlsoAStackPointerSub,
    VeryLikelyPartOfPrologue,
}

impl PrologueInstructionType {
    pub fn is_not_expected(&self) -> bool {
        matches!(self, Self::NotExpectedInPrologue)
    }
}
