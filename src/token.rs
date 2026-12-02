//! 詞法層：定義 Token，並將來源文字切分成帶有行列位置的 token。

use crate::error::CompileError;

#[derive(Clone, Debug)]
pub(crate) struct Token {
	pub(crate) text: String,
	pub(crate) line: usize,
	pub(crate) column: usize,
}

pub(crate) fn is_identifier(text: &str) -> bool {
	let mut chars = text.chars();
	matches!(chars.next(), Some(c) if c == '_' || c.is_ascii_alphabetic())
		&& chars.all(|c| c == '_' || c.is_ascii_alphanumeric())
}

pub(crate) fn tokenize(source: &str) -> Result<Vec<Token>, CompileError> {
	let bytes = source.as_bytes();
	let mut tokens = Vec::new();
	let (mut i, mut line, mut column) = (0, 1, 1);
	while i < bytes.len() {
		let start = i;
		let (start_line, start_column) = (line, column);
		let b = bytes[i];
		if b.is_ascii_whitespace() {
			while i < bytes.len() && bytes[i].is_ascii_whitespace() {
				if bytes[i] == b'\n' { line += 1; column = 1; } else { column += 1; }
				i += 1;
			}
			continue;
		}
		if bytes.get(i..i + 2) == Some(b"//") {
			while i < bytes.len() && bytes[i] != b'\n' { i += 1; column += 1; }
			continue;
		}
		if bytes.get(i..i + 2) == Some(b"/*") {
			i += 2; column += 2;
			let mut closed = false;
			while i + 1 < bytes.len() {
				if bytes[i..i + 2] == *b"*/" { i += 2; column += 2; closed = true; break; }
				if bytes[i] == b'\n' { line += 1; column = 1; i += 1; } else { i += 1; column += 1; }
			}
			if !closed { return Err(CompileError { line: start_line, column: start_column, message: "unterminated block comment".into() }); }
			continue;
		}
		if b == b'"' || b == b'\'' {
			let quote = b; i += 1; column += 1;
			let mut closed = false;
			while i < bytes.len() {
				if bytes[i] == quote { i += 1; column += 1; closed = true; break; }
				if bytes[i] == b'\n' { return Err(CompileError { line, column, message: "newline in literal".into() }); }
				if bytes[i] == b'\\' {
					i += 1; column += 1;
					if i >= bytes.len() { break; }
				}
				let ch_len = source[i..].chars().next().unwrap().len_utf8();
				i += ch_len; column += 1;
			}
			if !closed { return Err(CompileError { line: start_line, column: start_column, message: "unterminated string/character literal".into() }); }
		} else if b.is_ascii_digit() {
			while i < bytes.len() && bytes[i].is_ascii_digit() { i += 1; column += 1; }
			if i < bytes.len() && bytes[i] == b'.' && bytes.get(i + 1).is_some_and(u8::is_ascii_digit) {
				i += 1; column += 1;
				while i < bytes.len() && bytes[i].is_ascii_digit() { i += 1; column += 1; }
				if i < bytes.len() && matches!(bytes[i], b'e' | b'E') {
					i += 1; column += 1;
					if i < bytes.len() && matches!(bytes[i], b'+' | b'-') { i += 1; column += 1; }
					while i < bytes.len() && bytes[i].is_ascii_digit() { i += 1; column += 1; }
				}
			}
			while i < bytes.len() && bytes[i].is_ascii_alphanumeric() { i += 1; column += 1; }
		} else if b == b'_' || b.is_ascii_alphabetic() {
			i += 1; column += 1;
			while i < bytes.len() && (bytes[i] == b'_' || bytes[i].is_ascii_alphanumeric()) { i += 1; column += 1; }
		} else {
			let two = bytes.get(i..i + 2).unwrap_or_default();
			if [b"->".as_slice(), b"==", b"!=", b"<=", b">=", b"&&", b"||"].contains(&two) {
				i += 2; column += 2;
			} else if b"{}[](),;:+-*/%<>=!&.".contains(&b) {
				i += 1; column += 1;
			} else {
				let character = source[i..].chars().next().unwrap();
				return Err(CompileError { line, column, message: format!("unexpected character {character:?}") });
			}
		}
		let text = source[start..i].to_string();
		tokens.push(Token { text, line: start_line, column: start_column });
	}
	tokens.push(Token { text: "<eof>".into(), line, column });
	Ok(tokens)
}

pub(crate) fn decode_literal(token: &Token) -> Result<String, CompileError> {
	let content = &token.text[1..token.text.len() - 1];
	let mut chars = content.chars();
	let mut result = String::new();
	while let Some(ch) = chars.next() {
		if ch != '\\' { result.push(ch); continue; }
		let escaped = chars.next().ok_or_else(|| CompileError::new(token, "incomplete escape"))?;
		match escaped {
			'n' => result.push('\n'), 'r' => result.push('\r'), 't' => result.push('\t'),
			'0' => result.push('\0'), '\\' => result.push('\\'), '"' => result.push('"'), '\'' => result.push('\''),
			other => return Err(CompileError::new(token, format!("unknown escape \\{other}"))),
		}
	}
	Ok(result)
}
