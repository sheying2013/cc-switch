//! 仓库坐标：路径与名称校验、托管平台识别、归档地址。

use super::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum GitRefParseOutcome {
    NeedMore,
    Invalid,
    Complete(Option<ProbedGitRef>),
}
