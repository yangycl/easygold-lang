//! 編譯期診斷型別，統一保留行列位置與錯誤訊息。

#[derive(Debug)]
pub(crate) struct CompileError {
	pub(crate) line: usize,
	pub(crate) column: usize,
	pub(crate) message: String,
}

impl CompileError {
	pub(crate) fn new(token: &crate::token::Token, message: impl Into<String>) -> Self {
		Self { line: token.line, column: token.column, message: message.into() }
	}

	pub(crate) fn global(message: impl Into<String>) -> Self {
		Self { line: 1, column: 1, message: message.into() }
	}
}

impl std::fmt::Display for CompileError {
	fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		write!(formatter, "{}:{}: {}", self.line, self.column, self.message)
	}
}
