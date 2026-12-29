#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum EpilogueInstructionType {
    NotExpectedInEpilogue,

    CouldBeTailCall {
        /// If auth tail call, the offset in bytes where the autibsp would be.
        /// If regular tail call, we just check if the previous instruction
        /// adjusts the stack pointer.
        offset_of_expected_autibsp: u8,
    },

    CouldBePartOfAuthTailCall {
        /// In bytes
        offset_of_expected_autibsp: u8,
    },

    VeryLikelyPartOfEpilogue,
}
