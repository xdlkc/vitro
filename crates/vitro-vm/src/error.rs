use std::fmt;
use vitro_syntax::Span;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuntimeErrorKind {
    MissingMain,
    ParseError,
    UndefinedSymbol,
    TypeError,
    ContractViolation,
    RefinementViolation,
    AssertionFailed,
    DivisionByZero,
    ArithmeticOverflow,
    IndexOutOfBounds,
    UnmockedCapability,
    IoError,
    StepLimitExceeded,
    TraceMismatch,
    InvalidTrace,
    ControlFlowError,
}

impl RuntimeErrorKind {
    pub fn as_str(self) -> &'static str {
        match self {
            RuntimeErrorKind::MissingMain => "missing_main",
            RuntimeErrorKind::ParseError => "parse_error",
            RuntimeErrorKind::UndefinedSymbol => "undefined_symbol",
            RuntimeErrorKind::TypeError => "type_error",
            RuntimeErrorKind::ContractViolation => "contract_violation",
            RuntimeErrorKind::RefinementViolation => "refinement_violation",
            RuntimeErrorKind::AssertionFailed => "assertion_failed",
            RuntimeErrorKind::DivisionByZero => "division_by_zero",
            RuntimeErrorKind::ArithmeticOverflow => "arithmetic_overflow",
            RuntimeErrorKind::IndexOutOfBounds => "index_out_of_bounds",
            RuntimeErrorKind::UnmockedCapability => "unmocked_capability",
            RuntimeErrorKind::IoError => "io_error",
            RuntimeErrorKind::StepLimitExceeded => "step_limit_exceeded",
            RuntimeErrorKind::TraceMismatch => "trace_mismatch",
            RuntimeErrorKind::InvalidTrace => "invalid_trace",
            RuntimeErrorKind::ControlFlowError => "control_flow_error",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeError {
    pub kind: RuntimeErrorKind,
    pub message: String,
    pub span: Option<Span>,
}

impl RuntimeError {
    pub fn new(kind: RuntimeErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            span: None,
        }
    }

    pub fn with_span(kind: RuntimeErrorKind, message: impl Into<String>, span: Span) -> Self {
        Self {
            kind,
            message: message.into(),
            span: Some(span),
        }
    }
}

impl fmt::Display for RuntimeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(span) = self.span {
            write!(
                f,
                "[{}] {} ({}:{})",
                self.kind.as_str(),
                self.message,
                span.line,
                span.col
            )
        } else {
            write!(f, "[{}] {}", self.kind.as_str(), self.message)
        }
    }
}

impl std::error::Error for RuntimeError {}
