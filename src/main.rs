use std::collections::{HashMap, HashSet};
use std::env;
use std::fmt::Write as FmtWrite;
use std::fs;
use std::path::PathBuf;
use std::process::{self, Command};
#[cfg(test)]
use std::io::Write as IoWrite;
#[cfg(test)]
use std::process::Stdio;

#[derive(Clone, Debug)]
struct Token {
	text: String,
	line: usize,
	column: usize,
}

#[derive(Debug)]
struct CompileError {
	line: usize,
	column: usize,
	message: String,
}

impl CompileError {
	fn new(token: &Token, message: impl Into<String>) -> Self {
		Self { line: token.line, column: token.column, message: message.into() }
	}

	fn global(message: impl Into<String>) -> Self {
		Self { line: 1, column: 1, message: message.into() }
	}
}

impl std::fmt::Display for CompileError {
	fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		write!(formatter, "{}:{}: {}", self.line, self.column, self.message)
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Type {
	I8, I16, I32, I64, Isize,
	U8, U16, U32, U64, Usize,
	F32, F64, Bool, Char, String, Void,
}

impl Type {
	fn parse(name: &str) -> Option<Self> {
		Some(match name {
			"i8" => Self::I8, "i16" => Self::I16, "i32" => Self::I32, "i64" => Self::I64,
			"isize" => Self::Isize, "u8" => Self::U8, "u16" => Self::U16, "u32" => Self::U32,
			"u64" => Self::U64, "usize" => Self::Usize, "f32" => Self::F32, "f64" => Self::F64,
			"bool" => Self::Bool, "char" => Self::Char, "string" => Self::String, "void" => Self::Void,
			_ => return None,
		})
	}

	fn is_integer(self) -> bool {
		matches!(self, Self::I8 | Self::I16 | Self::I32 | Self::I64 | Self::Isize | Self::U8 | Self::U16 | Self::U32 | Self::U64 | Self::Usize)
	}

	fn is_signed(self) -> bool { matches!(self, Self::I8 | Self::I16 | Self::I32 | Self::I64 | Self::Isize) }
	fn is_numeric(self) -> bool { self.is_integer() || matches!(self, Self::F32 | Self::F64) }
	fn is_float(self) -> bool { matches!(self, Self::F32 | Self::F64) }

	fn c_type(self) -> &'static str {
		match self {
			Self::I8 => "int8_t", Self::I16 => "int16_t", Self::I32 => "int32_t", Self::I64 => "int64_t",
			Self::Isize => "intptr_t", Self::U8 => "uint8_t", Self::U16 => "uint16_t", Self::U32 => "uint32_t",
			Self::U64 => "uint64_t", Self::Usize => "uintptr_t", Self::F32 => "float", Self::F64 => "double",
			Self::Bool => "bool", Self::Char => "char", Self::String => "const char *", Self::Void => "void",
		}
	}

	fn int_limits(self) -> Option<(i128, u128)> {
		Some(match self {
			Self::I8 => (i8::MIN as i128, i8::MAX as u128), Self::I16 => (i16::MIN as i128, i16::MAX as u128),
			Self::I32 => (i32::MIN as i128, i32::MAX as u128), Self::I64 => (i64::MIN as i128, i64::MAX as u128),
			Self::Isize => (isize::MIN as i128, isize::MAX as u128), Self::U8 => (0, u8::MAX as u128),
			Self::U16 => (0, u16::MAX as u128), Self::U32 => (0, u32::MAX as u128), Self::U64 => (0, u64::MAX as u128),
			Self::Usize => (0, usize::MAX as u128), _ => return None,
		})
	}
}

fn parse_parameter_type(token: &Token) -> Result<(&str, ParamMode), CompileError> {
	if let Some(base) = token.text.strip_suffix("tak") {
		if Type::parse(base).is_some() { return Ok((base, ParamMode::Take)); }
	}
	if let Some(base) = token.text.strip_suffix("mu") {
		if Type::parse(base).is_some() { return Ok((base, ParamMode::MutBorrow)); }
	}
	if Type::parse(&token.text).is_some() { return Ok((&token.text, ParamMode::Borrow)); }
	Err(CompileError::new(token, format!("unknown type or invalid modifier in {:?}; use a base type optionally followed immediately by `mu` or `tak`", token.text)))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ParamMode { Borrow, MutBorrow, Take }

impl ParamMode {
	fn mutable_binding(self) -> bool { self == Self::MutBorrow }
}

#[derive(Clone, Debug)]
struct Param { name: String, ty: Type, mode: ParamMode, mutable_binding: bool }

#[derive(Clone, Debug)]
struct Function { name: String, params: Vec<Param>, return_type: Type, body: Vec<Stmt>, line: usize }

#[derive(Clone, Debug)]
struct Expr { kind: ExprKind, token: Token, ty: Option<Type> }

#[derive(Clone, Debug)]
enum ExprKind {
	Int(i128, Type), Float(f64, Type), Bool(bool), Char(u8), String(String), Name(String),
	Unary(UnaryOp, Box<Expr>), Binary(BinaryOp, Box<Expr>, Box<Expr>),
	Call(String, Vec<Expr>), Array(Vec<Expr>), Index(Box<Expr>, Box<Expr>),
}

#[derive(Clone, Copy, Debug)]
enum UnaryOp { Neg, Not, MutBorrow }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BinaryOp { Or, And, Eq, Ne, Lt, Le, Gt, Ge, Add, Sub, Mul, Div, Mod }

#[derive(Clone, Debug)]
enum Update { Assign(String, Expr, Token), Value(Expr) }

#[derive(Clone, Debug)]
struct Stmt { kind: StmtKind, token: Token }

#[derive(Clone, Debug)]
enum StmtKind {
	Let { name: String, ty: Type, mutable: bool, array_len: Option<usize>, value: Expr },
	Assign { name: String, value: Expr }, AssignIndex { name: String, index: Expr, value: Expr }, Return(Option<Expr>),
	If { condition: Expr, yes: Vec<Stmt>, no: Vec<Stmt> },
	While { condition: Expr, body: Vec<Stmt>, update: Option<Update>, update_target: Option<String> },
	Call(Expr),
}

fn is_identifier(text: &str) -> bool {
	let mut chars = text.chars();
	matches!(chars.next(), Some(c) if c == '_' || c.is_ascii_alphabetic())
		&& chars.all(|c| c == '_' || c.is_ascii_alphanumeric())
}

fn tokenize(source: &str) -> Result<Vec<Token>, CompileError> {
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
			} else if b"{}[](),;:+-*/%<>=!&".contains(&b) {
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

fn decode_literal(token: &Token) -> Result<String, CompileError> {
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

struct Parser {
	tokens: Vec<Token>,
	index: usize,
	arities: HashMap<String, usize>,
}

impl Parser {
	fn new(source: &str) -> Result<Self, CompileError> {
		let tokens = tokenize(source)?;
		let arities = Self::collect_arities(&tokens);
		Ok(Self { tokens, index: 0, arities })
	}

	fn collect_arities(tokens: &[Token]) -> HashMap<String, usize> {
		let mut arities = HashMap::from([(String::from("print"), 1), (String::from("input"), 1)]);
		let mut i = 0;
		while i + 2 < tokens.len() {
			if tokens[i].text != "fn" || !is_identifier(&tokens[i + 1].text) { i += 1; continue; }
			let name = tokens[i + 1].text.clone();
			let mut cursor = i + 2;
			let parenthesized = tokens[cursor].text == "(";
			if parenthesized { cursor += 1; }
			let mut count = 0;
			while cursor < tokens.len() && tokens[cursor].text != "->" && tokens[cursor].text != "<eof>" {
				if parenthesized && tokens[cursor].text == ")" { break; }
				if tokens[cursor].text == "mut" { cursor += 1; }
				if cursor >= tokens.len() || !is_identifier(&tokens[cursor].text) { break; }
				cursor += 1;
				if tokens.get(cursor).is_some_and(|t| t.text == ":") { cursor += 1; }
				let Some(type_token) = tokens.get(cursor) else { break; };
				let base = type_token.text.strip_suffix("tak").or_else(|| type_token.text.strip_suffix("mu")).unwrap_or(&type_token.text);
				if Type::parse(base).filter(|ty| *ty != Type::Void).is_none() { break; }
				count += 1; cursor += 1;
				if tokens.get(cursor).is_some_and(|t| t.text == ",") { cursor += 1; }
			}
			arities.insert(name, count);
			i = cursor.saturating_add(1);
		}
		arities
	}

	fn current(&self) -> &Token { &self.tokens[self.index] }
	fn peek(&self, offset: usize) -> &Token { &self.tokens[(self.index + offset).min(self.tokens.len() - 1)] }
	fn take(&mut self) -> Token { let token = self.current().clone(); self.index += 1; token }
	fn accept(&mut self, text: &str) -> bool { if self.current().text == text { self.take(); true } else { false } }
	fn expect(&mut self, text: &str) -> Result<Token, CompileError> {
		if self.current().text == text { Ok(self.take()) } else { Err(CompileError::new(self.current(), format!("expected {text:?}, found {:?}", self.current().text))) }
	}
	fn identifier(&mut self) -> Result<Token, CompileError> {
		if is_identifier(&self.current().text) { Ok(self.take()) } else { Err(CompileError::new(self.current(), "expected identifier")) }
	}

	fn parse(mut self) -> Result<Vec<Function>, CompileError> {
		let mut functions = Vec::new();
		while self.current().text != "<eof>" { functions.push(self.function()?); }
		if functions.is_empty() { return Err(CompileError::new(self.current(), "expected at least one function")); }
		Ok(functions)
	}

	fn function(&mut self) -> Result<Function, CompileError> {
		let start = self.expect("fn")?;
		let name = self.identifier()?.text;
		let parenthesized = self.accept("(");
		let mut params = Vec::new();
		loop {
			if self.current().text == "->" || (parenthesized && self.current().text == ")") { break; }
			let mutable = self.accept("mut");
			let param = self.identifier()?;
			self.accept(":");
			let type_token = self.identifier()?;
			let (base, mode) = parse_parameter_type(&type_token)?;
			let ty = Type::parse(base).filter(|ty| *ty != Type::Void).ok_or_else(|| CompileError::new(&type_token, format!("invalid parameter type {:?}", type_token.text)))?;
			let mode = if mutable && mode == ParamMode::Borrow { ParamMode::MutBorrow } else { mode };
			params.push(Param { name: param.text, ty, mode, mutable_binding: mutable || mode.mutable_binding() });
			if self.accept(",") { continue; }
			if parenthesized && self.current().text != ")" { return Err(CompileError::new(self.current(), "expected ',' or ')' after parameter")); }
		}
		if parenthesized { self.expect(")")?; }
		self.expect("->")?;
		let return_token = self.identifier()?;
		let return_type = Type::parse(&return_token.text).ok_or_else(|| CompileError::new(&return_token, "unknown return type"))?;
		let body = self.block()?;
		Ok(Function { name, params, return_type, body, line: start.line })
	}

	fn block(&mut self) -> Result<Vec<Stmt>, CompileError> {
		self.expect("{")?;
		let mut statements = Vec::new();
		while self.current().text != "}" && self.current().text != "<eof>" { statements.push(self.statement()?); }
		self.expect("}")?;
		Ok(statements)
	}

	fn statement(&mut self) -> Result<Stmt, CompileError> {
		let start = self.current().clone();
		if is_identifier(&start.text) {
			let type_text = self.peek(1).text.clone();
			let (base, mutable) = type_text.strip_suffix("mu").map_or((type_text.as_str(), false), |s| (s, true));
			if Type::parse(base).is_some() && self.peek(2).text == "[" && self.peek(3).text == "]" && self.peek(4).text == "=" {
				let name = self.take().text;
				let type_token = self.take();
				let element_type = Type::parse(type_token.text.strip_suffix("mu").unwrap_or(&type_token.text)).unwrap();
				if matches!(element_type, Type::String | Type::Void) {
					return Err(CompileError::new(&type_token, "arrays currently support only Copy scalar element types"));
				}
				self.expect("[")?;
				self.expect("]")?;
				self.expect("=")?;
				let value = self.expression(1)?;
				self.expect(";")?;
				let ExprKind::Array(ref elements) = value.kind else {
					return Err(CompileError::new(&value.token, "array declaration requires an array literal such as `[1, 2, 3]`"));
				};
				return Ok(Stmt { kind: StmtKind::Let { name, ty: element_type, mutable, array_len: Some(elements.len()), value }, token: start });
			}
			if Type::parse(base).is_some() && self.peek(2).text == "=" {
				let name = self.take().text;
				let type_token = self.take();
				let base = type_token.text.strip_suffix("tak").or_else(|| type_token.text.strip_suffix("mu")).unwrap_or(&type_token.text);
				let ty = Type::parse(base).unwrap();
				if ty == Type::Void { return Err(CompileError::new(&start, "variables cannot have type void")); }
				self.expect("=")?;
				let value = self.expression(1)?;
				self.expect(";")?;
				return Ok(Stmt { kind: StmtKind::Let { name, ty, mutable, array_len: None, value }, token: start });
			}
			if self.peek(1).text == "[" {
				let name = self.take().text;
				self.expect("[")?;
				let index = self.expression(1)?;
				self.expect("]")?;
				if self.accept("=") {
					let value = self.expression(1)?;
					self.expect(";")?;
					return Ok(Stmt { kind: StmtKind::AssignIndex { name, index, value }, token: start });
				}
				return Err(CompileError::new(&start, "an indexed expression is only allowed in an assignment or another expression"));
			}
			if self.peek(1).text == "=" {
				let name = self.take().text; self.take();
				let value = self.expression(1)?; self.expect(";")?;
				return Ok(Stmt { kind: StmtKind::Assign { name, value }, token: start });
			}
		}
		if self.accept("return") {
			let value = if self.current().text == ";" { None } else { Some(self.expression(1)?) };
			self.expect(";")?;
			return Ok(Stmt { kind: StmtKind::Return(value), token: start });
		}
		if self.accept("if") {
			let condition = self.condition()?; let yes = self.block()?;
			let no = if self.accept("else") { if self.current().text == "if" { vec![self.statement()?] } else { self.block()? } } else { Vec::new() };
			return Ok(Stmt { kind: StmtKind::If { condition, yes, no }, token: start });
		}
		if self.accept("while") {
			let condition = self.condition()?; let body = self.block()?;
			return Ok(Stmt { kind: StmtKind::While { condition, body, update: None, update_target: None }, token: start });
		}
		if self.accept("for") {
			let condition = self.expression(1)?; self.expect(";")?;
			let update = if is_identifier(&self.current().text) && self.peek(1).text == "=" {
				let target = self.take(); self.take();
				Update::Assign(target.text.clone(), self.expression(1)?, target)
			} else { Update::Value(self.expression(1)?) };
			let body = self.block()?;
			return Ok(Stmt { kind: StmtKind::While { condition, body, update: Some(update), update_target: None }, token: start });
		}
		let expr = self.expression(1)?; self.expect(";")?;
		if !matches!(expr.kind, ExprKind::Call(_, _)) { return Err(CompileError::new(&start, "only function calls can be expression statements")); }
		Ok(Stmt { kind: StmtKind::Call(expr), token: start })
	}

	fn condition(&mut self) -> Result<Expr, CompileError> {
		if self.accept("(") { let expr = self.expression(1)?; self.expect(")")?; Ok(expr) } else { self.expression(1) }
	}

	fn expression(&mut self, min_precedence: u8) -> Result<Expr, CompileError> {
		let mut left = self.prefix()?;
		loop {
			if self.accept("[") {
				let token = left.token.clone();
				let index = self.expression(1)?;
				self.expect("]")?;
				left = Expr { kind: ExprKind::Index(Box::new(left), Box::new(index)), token, ty: None };
				continue;
			}
			let Some((op, precedence)) = binary_operator(&self.current().text) else { break; };
			if precedence < min_precedence { break; }
			let token = self.take();
			let right = self.expression(precedence + 1)?;
			left = Expr { kind: ExprKind::Binary(op, Box::new(left), Box::new(right)), token, ty: None };
		}
		Ok(left)
	}

	fn prefix(&mut self) -> Result<Expr, CompileError> {
		let token = self.current().clone();
		if self.accept("!") { return Ok(Expr { kind: ExprKind::Unary(UnaryOp::Not, Box::new(self.expression(7)?)), token, ty: None }); }
		if self.accept("-") { return Ok(Expr { kind: ExprKind::Unary(UnaryOp::Neg, Box::new(self.expression(7)?)), token, ty: None }); }
		if self.accept("&") {
			self.expect("mu")?;
			let name = self.identifier()?;
			let value = Expr { kind: ExprKind::Name(name.text.clone()), token: name, ty: None };
			return Ok(Expr { kind: ExprKind::Unary(UnaryOp::MutBorrow, Box::new(value)), token, ty: None });
		}
		if self.accept("[") {
			let mut elements = Vec::new();
			if self.current().text != "]" {
				loop {
					elements.push(self.expression(1)?);
					if !self.accept(",") { break; }
					if self.current().text == "]" { break; }
				}
			}
			self.expect("]")?;
			return Ok(Expr { kind: ExprKind::Array(elements), token, ty: None });
		}
		if self.accept("(") { let expr = self.expression(1)?; self.expect(")")?; return Ok(expr); }
		if token.text == "true" || token.text == "false" { self.take(); return Ok(Expr { kind: ExprKind::Bool(token.text == "true"), token, ty: None }); }
		if token.text.starts_with('"') {
			self.take(); let value = decode_literal(&token)?;
			if value.contains('\0') { return Err(CompileError::new(&token, "string literals cannot contain NUL")); }
			return Ok(Expr { kind: ExprKind::String(value), token, ty: None });
		}
		if token.text.starts_with('\'') {
			self.take(); let value = decode_literal(&token)?;
			if value.len() != 1 || !value.is_ascii() { return Err(CompileError::new(&token, "char must be exactly one ASCII byte")); }
			return Ok(Expr { kind: ExprKind::Char(value.as_bytes()[0]), token, ty: None });
		}
		if token.text.as_bytes().first().is_some_and(u8::is_ascii_digit) {
			self.take();
			let suffixes = ["isize", "usize", "i8", "i16", "i32", "i64", "u8", "u16", "u32", "u64", "f32", "f64", "u"];
			let suffix = suffixes.iter().find(|suffix| token.text.ends_with(**suffix)).copied();
			let number_text = suffix.map_or(token.text.as_str(), |s| &token.text[..token.text.len() - s.len()]);
			let ty = match suffix { Some("u") => Type::U32, Some(s) => Type::parse(s).unwrap(), None if number_text.contains('.') => Type::F64, None => Type::I32 };
			if ty.is_float() {
				let value = number_text.parse::<f64>().map_err(|_| CompileError::new(&token, "invalid floating-point literal"))?;
				if !value.is_finite() { return Err(CompileError::new(&token, "float literal must be finite")); }
				return Ok(Expr { kind: ExprKind::Float(value, ty), token, ty: None });
			}
			let value = number_text.parse::<i128>().map_err(|_| CompileError::new(&token, "integer literal is too large"))?;
			return Ok(Expr { kind: ExprKind::Int(value, ty), token, ty: None });
		}
		if is_identifier(&token.text) {
			self.take();
			let name = token.text.clone();
			if self.accept("(") {
				let mut args = Vec::new();
				if self.current().text != ")" { loop { args.push(self.expression(1)?); if !self.accept(",") { break; } } }
				self.expect(")")?;
				return Ok(Expr { kind: ExprKind::Call(name, args), token, ty: None });
			}
			if let Some(&arity) = self.arities.get(&name) {
				if arity > 0 && starts_expression(self.current()) {
					let mut args = Vec::with_capacity(arity);
					for index in 0..arity {
						args.push(self.expression(1)?);
						if index + 1 < arity { self.accept(","); }
					}
					return Ok(Expr { kind: ExprKind::Call(name, args), token, ty: None });
				}
				if arity == 0 { return Ok(Expr { kind: ExprKind::Call(name, Vec::new()), token, ty: None }); }
			}
			return Ok(Expr { kind: ExprKind::Name(name), token, ty: None });
		}
		Err(CompileError::new(&token, format!("expected expression, found {:?}", token.text)))
	}
}

fn starts_expression(token: &Token) -> bool {
	token.text == "(" || token.text == "!" || token.text == "-" || token.text == "&" || token.text == "true" || token.text == "false"
		|| token.text.starts_with('"') || token.text.starts_with('\'')
		|| token.text.as_bytes().first().is_some_and(u8::is_ascii_digit)
		|| (is_identifier(&token.text) && !["else", "return", "if", "while", "for"].contains(&token.text.as_str()))
}

fn binary_operator(text: &str) -> Option<(BinaryOp, u8)> {
	Some(match text {
		"||" => (BinaryOp::Or, 1), "&&" => (BinaryOp::And, 2), "==" => (BinaryOp::Eq, 3), "!=" => (BinaryOp::Ne, 3),
		"<" => (BinaryOp::Lt, 4), "<=" => (BinaryOp::Le, 4), ">" => (BinaryOp::Gt, 4), ">=" => (BinaryOp::Ge, 4),
		"+" => (BinaryOp::Add, 5), "-" => (BinaryOp::Sub, 5), "*" => (BinaryOp::Mul, 6),
		"/" => (BinaryOp::Div, 6), "%" => (BinaryOp::Mod, 6), _ => return None,
	})
}

#[derive(Clone, Debug)]
enum OwnershipState {
	Owned,
	MutableOwned,
	Borrowed,
	MutBorrowed,
	Moved(Token),
}

#[derive(Clone, Debug)]
struct VariableInfo {
	ty: Type,
	state: OwnershipState,
	array_len: Option<usize>,
}

impl VariableInfo {
	fn mutable(&self) -> bool { matches!(self.state, OwnershipState::MutableOwned | OwnershipState::MutBorrowed) }
}

struct Checker {
	functions: HashMap<String, (Vec<Param>, Type)>,
	scopes: Vec<HashMap<String, VariableInfo>>,
	return_type: Type,
}

impl Checker {
	fn new(functions: &[Function]) -> Self {
		let signatures = functions.iter().map(|f| (f.name.clone(), (f.params.clone(), f.return_type))).collect();
		Self { functions: signatures, scopes: Vec::new(), return_type: Type::Void }
	}

	fn check(&mut self, functions: &mut [Function]) -> Result<(), CompileError> {
		let main = self.functions.get("main").ok_or_else(|| CompileError::global("missing entry point `fn main -> i32`"))?;
		if !main.0.is_empty() || main.1 != Type::I32 { return Err(CompileError::global("main must have signature `fn main -> i32`")); }
		for function in functions {
			if function.name == "print" || function.name == "input" {
				return Err(CompileError { line: function.line, column: 1, message: format!("function name {:?} is reserved", function.name) });
			}
			self.return_type = function.return_type;
			self.scopes = vec![HashMap::new()];
			for param in &function.params {
				let state = match param.mode {
					ParamMode::Borrow => OwnershipState::Borrowed,
					ParamMode::MutBorrow => OwnershipState::MutBorrowed,
					ParamMode::Take if param.mutable_binding => OwnershipState::MutableOwned,
					ParamMode::Take => OwnershipState::Owned,
				};
				if self.scopes[0].insert(param.name.clone(), VariableInfo { ty: param.ty, state, array_len: None }).is_some() {
					return Err(CompileError { line: function.line, column: 1, message: format!("duplicate parameter {:?}", param.name) });
				}
			}
			let returns = self.check_block(&mut function.body, false)?;
			if function.return_type != Type::Void && !returns {
				return Err(CompileError { line: function.line, column: 1, message: format!("function {:?} may finish without returning", function.name) });
			}
		}
		Ok(())
	}

	fn fail(token: &Token, message: impl Into<String>) -> CompileError { CompileError::new(token, message) }
	fn lookup(&self, name: &str, token: &Token) -> Result<VariableInfo, CompileError> {
		let info = self.scopes.iter().rev().find_map(|scope| scope.get(name)).cloned()
			.ok_or_else(|| Self::fail(token, format!("unknown variable {name:?}")))?;
		if let OwnershipState::Moved(move_token) = &info.state {
			return Err(Self::fail(token, format!("UseAfterMove: variable {name:?} was moved at {}:{} and is used again here", move_token.line, move_token.column)));
		}
		Ok(info)
	}

	fn variable_mut(&mut self, name: &str) -> Option<&mut VariableInfo> {
		self.scopes.iter_mut().rev().find_map(|scope| scope.get_mut(name))
	}

	fn consume_name(&mut self, name: &str, token: &Token) -> Result<(), CompileError> {
		let info = self.lookup(name, token)?;
		if matches!(info.state, OwnershipState::Borrowed | OwnershipState::MutBorrowed) {
			return Err(Self::fail(token, format!("cannot move borrowed variable {name:?}; it is owned by the caller")));
		}
		if let Some(variable) = self.variable_mut(name) { variable.state = OwnershipState::Moved(token.clone()); }
		Ok(())
	}

	fn check_call(&mut self, call_name: &str, args: &mut [Expr], call_token: &Token, allow_void: bool) -> Result<Type, CompileError> {
		if call_name == "print" { return Err(Self::fail(call_token, "print is a statement, not an expression")); }
		if call_name == "input" { return Err(Self::fail(call_token, "input is a statement, not an expression")); }
		let (params, return_type) = self.functions.get(call_name).cloned()
			.ok_or_else(|| Self::fail(call_token, format!("unknown function {call_name:?}")))?;
		if params.len() != args.len() {
			return Err(Self::fail(call_token, format!("function {call_name:?} expects {} argument(s)", params.len())));
		}

		let mut aliases: HashMap<String, Vec<ParamMode>> = HashMap::new();
		for (arg, param) in args.iter().zip(&params) {
			if let ExprKind::Name(name) = &arg.kind { aliases.entry(name.clone()).or_default().push(param.mode); }
		}
		for (name, modes) in aliases {
			let has_mut = modes.contains(&ParamMode::MutBorrow);
			let has_take = modes.contains(&ParamMode::Take);
			if (has_mut || has_take) && modes.len() > 1 {
				return Err(Self::fail(call_token, format!("AliasingConflict: variable {name:?} is passed more than once with a mutable borrow or move")));
			}
		}

		for (arg, param) in args.iter_mut().zip(params) {
			if matches!(arg.kind, ExprKind::Array(_)) { return Err(Self::fail(&arg.token, "arrays cannot be passed to functions yet")); }
			let actual = match param.mode {
				ParamMode::Borrow => self.check_expr(arg, false)?,
				ParamMode::MutBorrow => {
					let ExprKind::Name(name) = &arg.kind else {
						return Err(Self::fail(&arg.token, "mutable borrow requires a mutable variable"));
					};
					let info = self.lookup(name, &arg.token)?;
					if !info.mutable() {
						return Err(Self::fail(&arg.token, format!("ImmutableBorrowAsMut: cannot mutably borrow immutable variable {name:?}")));
					}
					self.check_expr(arg, false)?
				}
				ParamMode::Take => {
					let value_type = self.check_expr(arg, false)?;
					if let ExprKind::Name(name) = &arg.kind { self.consume_name(name, &arg.token)?; }
					value_type
				}
			};
			if actual != param.ty {
				return Err(Self::fail(&arg.token, format!("argument to {call_name:?} must be {:?}, found {actual:?}", param.ty)));
			}
		}
		if return_type == Type::Void && !allow_void { return Err(Self::fail(call_token, "void call cannot be used as a value")); }
		Ok(return_type)
	}

	fn check_block(&mut self, statements: &mut [Stmt], new_scope: bool) -> Result<bool, CompileError> {
		if new_scope { self.scopes.push(HashMap::new()); }
		let mut returns = false;
		for statement in statements {
			if returns { return Err(Self::fail(&statement.token, "unreachable statement")); }
			returns = self.check_stmt(statement)?;
		}
		if new_scope { self.scopes.pop(); }
		Ok(returns)
	}

	fn check_stmt(&mut self, stmt: &mut Stmt) -> Result<bool, CompileError> {
		match &mut stmt.kind {
			StmtKind::Let { name, ty, mutable, array_len, value } => {
				if self.scopes.iter().any(|scope| scope.contains_key(name)) { return Err(Self::fail(&stmt.token, format!("variable {name:?} is already declared"))); }
				let actual = self.check_expr(value, false)?;
				if let Some(expected_len) = array_len {
					let ExprKind::Array(elements) = &value.kind else { return Err(Self::fail(&stmt.token, "array declaration requires an array literal")); };
					if elements.len() != *expected_len { return Err(Self::fail(&stmt.token, "array literal length mismatch")); }
					if actual != *ty { return Err(Self::fail(&stmt.token, format!("array elements must have type {ty:?}, found {actual:?}"))); }
				} else {
					if matches!(value.kind, ExprKind::Array(_)) { return Err(Self::fail(&stmt.token, "array literal requires an array type such as `i32[]`")); }
					if actual != *ty { return Err(Self::fail(&stmt.token, format!("cannot initialize {ty:?} with {actual:?}"))); }
					if *ty == Type::String {
						if let ExprKind::Name(source) = &value.kind { self.consume_name(source, &value.token)?; }
					}
				}
				let state = if *mutable { OwnershipState::MutableOwned } else { OwnershipState::Owned };
				self.scopes.last_mut().unwrap().insert(name.clone(), VariableInfo { ty: *ty, state, array_len: *array_len }); Ok(false)
			}
			StmtKind::Assign { name, value } => {
				let info = self.lookup(name, &stmt.token)?;
				if !info.mutable() { return Err(Self::fail(&stmt.token, format!("cannot assign immutable variable {name:?}; add `mu` to its type"))); }
				if matches!(value.kind, ExprKind::Array(_)) { return Err(Self::fail(&value.token, "array literals can only initialize array variables")); }
				let actual = self.check_expr(value, false)?;
				if actual != info.ty { return Err(Self::fail(&stmt.token, format!("cannot assign {actual:?} to {:?}", info.ty))); }
				if info.ty == Type::String {
					if let ExprKind::Name(source) = &value.kind {
						if source != name { self.consume_name(source, &value.token)?; }
					}
				}
				Ok(false)
			}
			StmtKind::AssignIndex { name, index, value } => {
				let info = self.lookup(name, &stmt.token)?;
				let Some(length) = info.array_len else { return Err(Self::fail(&stmt.token, format!("{name:?} is not an array"))); };
				if !info.mutable() { return Err(Self::fail(&stmt.token, format!("cannot modify an element of immutable array {name:?}; declare it with `mu`"))); }
				self.check_array_index(index, length)?;
				let actual = self.check_expr(value, false)?;
				if actual != info.ty { return Err(Self::fail(&stmt.token, format!("array element has type {:?}, found {actual:?}", info.ty))); }
				Ok(false)
			}
			StmtKind::Return(value) => {
				match value {
					None if self.return_type != Type::Void => return Err(Self::fail(&stmt.token, format!("expected {:?} return value", self.return_type))),
					Some(_) if self.return_type == Type::Void => return Err(Self::fail(&stmt.token, "void function cannot return a value")),
					Some(expr) => {
						if matches!(expr.kind, ExprKind::Array(_)) { return Err(Self::fail(&expr.token, "arrays cannot be returned yet")); }
						let actual = self.check_expr(expr, false)?;
						if actual != self.return_type { return Err(Self::fail(&stmt.token, format!("expected {:?}, found {actual:?}", self.return_type))); }
						if self.return_type == Type::String {
							if let ExprKind::Name(name) = &expr.kind {
								let info = self.lookup(name, &expr.token)?;
								if matches!(info.state, OwnershipState::Borrowed | OwnershipState::MutBorrowed) {
									return Err(Self::fail(&expr.token, format!("cannot return borrowed variable {name:?}; this would outlive its owner")));
								}
								self.consume_name(name, &expr.token)?;
							}
						}
					}
					None => {}
				} Ok(true)
			}
			StmtKind::If { condition, yes, no } => {
				if self.check_expr(condition, false)? != Type::Bool { return Err(Self::fail(&condition.token, "if condition must be bool")); }
				let before = self.scopes.clone();
				let yes_returns = self.check_block(yes, true)?;
				let after_yes = self.scopes.clone();
				self.scopes = before.clone();
				let no_returns = if no.is_empty() { false } else { self.check_block(no, true)? };
				let after_no = self.scopes.clone();
				self.scopes = merge_branch_states(before, after_yes, after_no);
				Ok(yes_returns && no_returns)
			}
			StmtKind::While { condition, body, update, update_target } => {
				if self.check_expr(condition, false)? != Type::Bool { return Err(Self::fail(&condition.token, "loop condition must be bool")); }
				if let Some(update) = update {
					let ExprKind::Binary(op, left, _) = &condition.kind else { return Err(Self::fail(&condition.token, "for condition must compare a control variable, e.g. `i < 50`")); };
					if !matches!(op, BinaryOp::Lt | BinaryOp::Le | BinaryOp::Gt | BinaryOp::Ge | BinaryOp::Eq | BinaryOp::Ne) { return Err(Self::fail(&condition.token, "invalid for-loop condition")); }
					let ExprKind::Name(name) = &left.kind else { return Err(Self::fail(&condition.token, "for condition must start with a control variable")); };
					let control = self.lookup(name, &condition.token)?;
					let control_type = control.ty;
					if !control.mutable() || !control_type.is_numeric() { return Err(Self::fail(&condition.token, "for control variable must be mutable and numeric")); }
					match update {
						Update::Assign(target, value, token) => {
							if target != name { return Err(Self::fail(token, format!("for update must assign to {name:?}"))); }
						let actual = self.check_expr(value, false)?;
						if actual != control_type { return Err(Self::fail(token, format!("for update must produce {control_type:?}"))); }
						}
						Update::Value(value) => {
							if matches!(value.kind, ExprKind::Array(_)) { return Err(Self::fail(&value.token, "array literals cannot be used as loop updates")); }
							let actual = self.check_expr(value, false)?;
							if actual != control_type { return Err(Self::fail(&value.token, format!("for update must produce {control_type:?}, found {actual:?}"))); }
						}
					}
					*update_target = Some(name.clone());
				}
				self.check_block(body, true)?; Ok(false)
			}
			StmtKind::Call(expr) => {
				if let ExprKind::Call(name, args) = &mut expr.kind {
					if name == "input" {
						if args.len() != 1 { return Err(Self::fail(&expr.token, "input expects exactly one `&mu variable` argument")); }
						let ExprKind::Unary(UnaryOp::MutBorrow, value) = &mut args[0].kind else {
							return Err(Self::fail(&args[0].token, "input requires an explicit mutable borrow: `input &mu variable;`"));
						};
						let ExprKind::Name(variable_name) = &value.kind else {
							return Err(Self::fail(&value.token, "input can mutably borrow only a named variable"));
						};
						let info = self.lookup(variable_name, &value.token)?;
						if !info.mutable() {
							return Err(Self::fail(&value.token, format!("ImmutableBorrowAsMut: input cannot mutably borrow immutable variable {variable_name:?}")));
						}
						if info.ty == Type::Void {
							return Err(Self::fail(&value.token, "input cannot read a void value"));
						}
						value.ty = Some(info.ty);
						args[0].ty = Some(info.ty);
						expr.ty = Some(Type::Void);
						return Ok(false);
					}
					if name == "print" {
						if args.len() != 1 { return Err(Self::fail(&expr.token, "print expects one value")); }
						if matches!(args[0].kind, ExprKind::Array(_)) { return Err(Self::fail(&args[0].token, "arrays cannot be printed directly; print an indexed element")); }
						let ty = self.check_expr(&mut args[0], false)?;
						if !ty.is_numeric() && !matches!(ty, Type::Bool | Type::Char | Type::String) { return Err(Self::fail(&expr.token, "print does not support this type")); }
						expr.ty = Some(Type::Void); return Ok(false);
					}
				}
				self.check_expr(expr, true)?; Ok(false)
			}
		}
	}

	fn check_array_index(&mut self, index: &mut Expr, length: usize) -> Result<(), CompileError> {
		let index_type = self.check_expr(index, false)?;
		if !index_type.is_integer() { return Err(Self::fail(&index.token, "array index must be an integer")); }
		if let Some(value) = constant_integer(index) {
			if value < 0 || value as u128 >= length as u128 {
				return Err(Self::fail(&index.token, format!("array index {value} is outside valid range 0..{length}")));
			}
		}
		Ok(())
	}

	fn check_expr(&mut self, expr: &mut Expr, allow_void: bool) -> Result<Type, CompileError> {
		let ty = match &mut expr.kind {
			ExprKind::Int(value, ty) => {
				let (min, max) = ty.int_limits().ok_or_else(|| Self::fail(&expr.token, "invalid integer type"))?;
				if *value < min || (*value >= 0 && *value as u128 > max) { return Err(Self::fail(&expr.token, format!("integer outside {:?} range", ty))); }
				*ty
			}
			ExprKind::Float(value, ty) => { if *ty == Type::F32 && value.abs() > f32::MAX as f64 { return Err(Self::fail(&expr.token, "float outside f32 range")); } *ty }
			ExprKind::Bool(_) => Type::Bool,
			ExprKind::Char(_) => Type::Char,
			ExprKind::String(value) => { if value.contains('\0') { return Err(Self::fail(&expr.token, "string cannot contain NUL")); } Type::String }
			ExprKind::Name(name) => {
				let info = self.lookup(name, &expr.token)?;
				if info.array_len.is_some() { return Err(Self::fail(&expr.token, format!("array {name:?} must be indexed before use"))); }
				info.ty
			}
			ExprKind::Array(elements) => {
				let Some(first) = elements.first_mut() else { return Err(Self::fail(&expr.token, "cannot infer the element type of an empty array")); };
				if matches!(first.kind, ExprKind::Array(_)) { return Err(Self::fail(&first.token, "nested arrays are not supported")); }
				let element_type = self.check_expr(first, false)?;
				if !element_type.is_numeric() && !matches!(element_type, Type::Bool | Type::Char) {
					return Err(Self::fail(&first.token, "arrays currently support only Copy scalar element types"));
				}
				for element in elements.iter_mut().skip(1) {
					if matches!(element.kind, ExprKind::Array(_)) { return Err(Self::fail(&element.token, "nested arrays are not supported")); }
					let actual = self.check_expr(element, false)?;
					if actual != element_type { return Err(Self::fail(&element.token, format!("array element type mismatch: expected {element_type:?}, found {actual:?}"))); }
				}
				element_type
			}
			ExprKind::Index(array, index) => {
				let ExprKind::Name(name) = &array.kind else { return Err(Self::fail(&array.token, "only named arrays can be indexed")); };
				let info = self.lookup(name, &array.token)?;
				let Some(length) = info.array_len else { return Err(Self::fail(&array.token, format!("{name:?} is not an array"))); };
				self.check_array_index(index, length)?;
				info.ty
			}
			ExprKind::Unary(op, inner) => {
				if matches!(inner.kind, ExprKind::Array(_)) { return Err(Self::fail(&inner.token, "array literals can only initialize array variables")); }
				if matches!(op, UnaryOp::Neg) {
					if let ExprKind::Int(value, operand_type) = &mut inner.kind {
						if operand_type.is_signed() && -*value >= operand_type.int_limits().unwrap().0 { *value = -*value; *operand_type }
						else { return Err(Self::fail(&expr.token, "negative literal outside signed type range")); }
					} else {
						let inner_type = self.check_expr(inner, false)?;
						if !inner_type.is_signed() && !inner_type.is_float() { return Err(Self::fail(&expr.token, "unary minus requires a signed number")); }
						inner_type
					}
				} else if matches!(op, UnaryOp::Not) {
					if self.check_expr(inner, false)? != Type::Bool { return Err(Self::fail(&expr.token, "! requires bool")); }
					Type::Bool
				} else {
					return Err(Self::fail(&expr.token, "`&mu` is only valid as the argument to `input`"));
				}
			}
			ExprKind::Binary(op, left, right) => {
				if matches!(left.kind, ExprKind::Array(_)) || matches!(right.kind, ExprKind::Array(_)) {
					return Err(Self::fail(&expr.token, "array literals can only initialize array variables"));
				}
				let lhs = self.check_expr(left, false)?; let rhs = self.check_expr(right, false)?;
				if *op == BinaryOp::Add && lhs == Type::String && rhs == Type::String { Type::String }
				else if matches!(op, BinaryOp::Or | BinaryOp::And) {
					if lhs != Type::Bool || rhs != Type::Bool { return Err(Self::fail(&expr.token, "logical operators require bool operands")); } Type::Bool
				} else if matches!(op, BinaryOp::Eq | BinaryOp::Ne | BinaryOp::Lt | BinaryOp::Le | BinaryOp::Gt | BinaryOp::Ge) {
					if lhs != rhs || !(lhs.is_numeric() || matches!(lhs, Type::Bool | Type::Char | Type::String)) { return Err(Self::fail(&expr.token, "comparison operands must have same scalar type")); }
					if lhs == Type::Bool && !matches!(op, BinaryOp::Eq | BinaryOp::Ne) { return Err(Self::fail(&expr.token, "bool supports only == and !=")); }
					if lhs == Type::String && !matches!(op, BinaryOp::Eq | BinaryOp::Ne) { return Err(Self::fail(&expr.token, "string supports only == and !=")); }
					Type::Bool
				} else {
					if lhs != rhs || !lhs.is_numeric() { return Err(Self::fail(&expr.token, "arithmetic needs matching numeric types (string supports only +)")); }
					if *op == BinaryOp::Mod && lhs.is_float() { return Err(Self::fail(&expr.token, "% requires integer operands")); }
					if matches!(op, BinaryOp::Div | BinaryOp::Mod) && is_constant_zero(right) { return Err(Self::fail(&right.token, "division or remainder by zero")); }
					lhs
				}
			}
			ExprKind::Call(name, args) => self.check_call(name, args, &expr.token, allow_void)?,
		};
		expr.ty = Some(ty); Ok(ty)
	}
}

fn merge_branch_states(
	mut before: Vec<HashMap<String, VariableInfo>>,
	after_yes: Vec<HashMap<String, VariableInfo>>,
	after_no: Vec<HashMap<String, VariableInfo>>,
) -> Vec<HashMap<String, VariableInfo>> {
	for scope_index in 0..before.len() {
		let names: Vec<String> = before[scope_index].keys().cloned().collect();
		for name in names {
			let yes_state = after_yes.get(scope_index).and_then(|scope| scope.get(&name)).map(|info| &info.state);
			let no_state = after_no.get(scope_index).and_then(|scope| scope.get(&name)).map(|info| &info.state);
			let moved = [yes_state, no_state].into_iter().flatten().find_map(|state| {
				if let OwnershipState::Moved(token) = state { Some(token.clone()) } else { None }
			});
			if let Some(token) = moved {
				if let Some(info) = before[scope_index].get_mut(&name) { info.state = OwnershipState::Moved(token); }
			}
		}
	}
	before
}

fn is_constant_zero(expr: &Expr) -> bool {
	match &expr.kind {
		ExprKind::Int(value, _) => *value == 0,
		ExprKind::Float(value, _) => *value == 0.0,
		ExprKind::Unary(UnaryOp::Neg, inner) => is_constant_zero(inner),
		_ => false,
	}
}

fn constant_integer(expr: &Expr) -> Option<i128> {
	match &expr.kind {
		ExprKind::Int(value, _) => Some(*value),
		ExprKind::Unary(UnaryOp::Neg, inner) => constant_integer(inner)?.checked_neg(),
		_ => None,
	}
}

struct CGenerator {
	needs_concat: bool,
	needs_bounds_check: bool,
	helpers: Vec<String>,
	signatures: HashMap<String, Vec<Param>>,
	mut_borrow_params: HashSet<String>,
	array_lengths: HashMap<(String, String), usize>,
	current_function: String,
}

impl CGenerator {
	fn new(functions: &[Function]) -> Self {
		let mut generator = Self {
			needs_concat: false,
			needs_bounds_check: false,
			helpers: Vec::new(),
			signatures: functions.iter().map(|f| (f.name.clone(), f.params.clone())).collect(),
			mut_borrow_params: HashSet::new(),
			array_lengths: HashMap::new(),
			current_function: String::new(),
		};
		for function in functions {
			generator.current_function.clone_from(&function.name);
			for statement in &function.body { generator.scan_stmt(statement); }
		}
		generator
	}

	fn scan_stmt(&mut self, stmt: &Stmt) {
		match &stmt.kind {
			StmtKind::Let { name, array_len, value, .. } => {
				if let Some(length) = array_len {
					self.needs_bounds_check = true;
					self.array_lengths.insert((self.current_function.clone(), name.clone()), *length);
				}
				self.scan_expr(value);
			}
			StmtKind::Assign { value, .. } => self.scan_expr(value),
			StmtKind::AssignIndex { name, index, value } => {
				self.needs_bounds_check = true;
				self.array_lengths.entry((self.current_function.clone(), name.clone())).or_insert(0);
				self.scan_expr(index); self.scan_expr(value);
			}
			StmtKind::Return(value) => if let Some(value) = value { self.scan_expr(value); },
			StmtKind::Call(expr) => self.scan_expr(expr),
			StmtKind::If { condition, yes, no } => { self.scan_expr(condition); for s in yes.iter().chain(no) { self.scan_stmt(s); } },
			StmtKind::While { condition, body, update, .. } => {
				self.scan_expr(condition); for s in body { self.scan_stmt(s); }
				if let Some(update) = update { match update { Update::Assign(_, e, _) | Update::Value(e) => self.scan_expr(e) } }
			}
		}
	}

	fn scan_expr(&mut self, expr: &Expr) {
		match &expr.kind {
			ExprKind::Binary(op, left, right) => {
				if *op == BinaryOp::Add && expr.ty == Some(Type::String) { self.needs_concat = true; }
				if matches!(op, BinaryOp::Div | BinaryOp::Mod) {
					let ty = left.ty.unwrap(); let name = format!("{}_{}", if *op == BinaryOp::Div { "div" } else { "mod" }, type_tag(ty));
					if !self.helpers.contains(&name) { self.helpers.push(name); }
				}
				self.scan_expr(left); self.scan_expr(right);
			}
			ExprKind::Unary(_, inner) => self.scan_expr(inner),
			ExprKind::Call(_, args) => for arg in args { self.scan_expr(arg); },
			ExprKind::Array(elements) => for element in elements { self.scan_expr(element); },
			ExprKind::Index(array, index) => { self.needs_bounds_check = true; self.scan_expr(array); self.scan_expr(index); },
			_ => {}
		}
	}

	fn generate(&mut self, functions: &[Function]) -> String {
		let mut out = String::from("#include <stdbool.h>\n#include <stdint.h>\n#include <inttypes.h>\n#include <stdio.h>\n#include <stdlib.h>\n#include <limits.h>\n#include <string.h>\n\n");
		if self.needs_concat { out.push_str(STRING_HELPER); out.push('\n'); }
		if self.needs_bounds_check { out.push_str(ARRAY_BOUNDS_HELPER); out.push('\n'); }
		for helper in &self.helpers { out.push_str(&self.division_helper(helper)); out.push('\n'); }
		for function in functions { let _ = writeln!(out, "{};", self.signature(function)); }
		out.push('\n');
		for function in functions { out.push_str(&self.function(function)); out.push('\n'); }
		out
	}

	fn signature(&self, function: &Function) -> String {
		let params = if function.params.is_empty() { "void".into() } else { function.params.iter().map(c_param_decl).collect::<Vec<_>>().join(", ") };
		format!("{} {}({})", function.return_type.c_type(), c_fn(&function.name), params)
	}

	fn function(&mut self, function: &Function) -> String {
		self.current_function.clone_from(&function.name);
		self.mut_borrow_params = function.params.iter()
			.filter(|param| param.mode == ParamMode::MutBorrow)
			.map(|param| param.name.clone())
			.collect();
		let mut lines = vec![format!("{} {{", self.signature(function))];
		self.block(&function.body, 1, &mut lines);
		self.mut_borrow_params.clear();
		lines.push("}".into()); lines.join("\n")
	}

	fn block(&self, statements: &[Stmt], depth: usize, lines: &mut Vec<String>) {
		let indent = "    ".repeat(depth);
		for stmt in statements {
			match &stmt.kind {
				StmtKind::Let { name, ty, mutable, array_len, value } => {
					if let Some(length) = array_len {
						let ExprKind::Array(elements) = &value.kind else { unreachable!("array declarations are validated before code generation") };
					let qualifiers = if *mutable { "" } else { "const " };
					let initializers = elements.iter().map(|element| self.expr(element)).collect::<Vec<_>>().join(", ");
					lines.push(format!("{indent}{qualifiers}{} {}[{length}] = {{{initializers}}};", ty.c_type(), c_var(name)));
					} else {
						lines.push(format!("{indent}{} = {};", c_decl(*ty, &c_var(name), *mutable), self.expr(value)));
					}
				}
				StmtKind::Assign { name, value } => lines.push(format!("{indent}{} = {};", self.name_ref(name), self.expr(value))),
				StmtKind::AssignIndex { name, index, value } => {
					let length = self.array_lengths.get(&(self.current_function.clone(), name.clone())).copied().unwrap_or(0);
					lines.push(format!("{indent}{}[eg_internal_array_index((uintmax_t)({}), {length})] = {};", c_var(name), self.expr(index), self.expr(value)));
				}
				StmtKind::Return(value) => lines.push(match value { Some(e) => format!("{indent}return {};", self.expr(e)), None => format!("{indent}return;") }),
				StmtKind::Call(expr) => {
					if let ExprKind::Call(name, args) = &expr.kind {
						if name == "print" {
							lines.push(self.print_stmt(&args[0], &indent));
						} else if name == "input" {
							let ExprKind::Unary(UnaryOp::MutBorrow, value) = &args[0].kind else { unreachable!("input is checked before code generation") };
							let ExprKind::Name(variable_name) = &value.kind else { unreachable!("input target is checked before code generation") };
							lines.push(self.input_stmt(variable_name, args[0].ty.unwrap(), &indent));
						} else {
							lines.push(format!("{indent}{};", self.expr(expr)));
						}
					}
				}
				StmtKind::If { condition, yes, no } => {
					lines.push(format!("{indent}if ({}) {{", self.expr(condition))); self.block(yes, depth + 1, lines);
					if no.is_empty() { lines.push(format!("{indent}}}")); }
					else { lines.push(format!("{indent}}} else {{")); self.block(no, depth + 1, lines); lines.push(format!("{indent}}}")); }
				}
				StmtKind::While { condition, body, update, update_target } => {
					lines.push(format!("{indent}while ({}) {{", self.expr(condition))); self.block(body, depth + 1, lines);
					if let (Some(update), Some(target)) = (update, update_target) {
						let next = match update { Update::Assign(_, expr, _) | Update::Value(expr) => self.expr(expr) };
						lines.push(format!("{}{} = {next};", "    ".repeat(depth + 1), self.name_ref(target)));
					}
					lines.push(format!("{indent}}}"));
				}
			}
		}
	}

	fn print_stmt(&self, expr: &Expr, indent: &str) -> String {
		let value = self.expr(expr);
		match expr.ty.unwrap() {
			Type::Bool => format!("{indent}printf(\"%s\\n\", ({value}) ? \"true\" : \"false\");"),
			Type::String => format!("{indent}printf(\"%s\\n\", {value});"),
			Type::Char => format!("{indent}printf(\"%c\\n\", {value});"),
			Type::F32 => format!("{indent}printf(\"%.9g\\n\", (double)({value}));"),
			Type::F64 => format!("{indent}printf(\"%.17g\\n\", {value});"),
			ty => {
				let (signed, width) = match ty {
					Type::I8 => (true, "8"), Type::I16 => (true, "16"), Type::I32 => (true, "32"), Type::I64 => (true, "64"), Type::Isize => (true, "PTR"),
					Type::U8 => (false, "8"), Type::U16 => (false, "16"), Type::U32 => (false, "32"), Type::U64 => (false, "64"), Type::Usize => (false, "PTR"), _ => unreachable!(),
				};
				format!("{indent}printf(\"%\" {}{} \"\\n\", {value});", if signed { "PRId" } else { "PRIu" }, width)
			}
		}
	}

	fn input_stmt(&self, name: &str, ty: Type, indent: &str) -> String {
		let c_name = self.name_ref(name);
		match ty {
			Type::Bool => format!("{indent}{{ int _tmp; if (scanf(\"%d\", &_tmp) != 1) {{ fputs(\"input error\\n\", stderr); exit(1); }} {c_name} = (_tmp != 0); }}"),
			Type::Char => format!("{indent}if (scanf(\" %c\", &{c_name}) != 1) {{ fputs(\"input error\\n\", stderr); exit(1); }}"),
			Type::F32 => format!("{indent}if (scanf(\"%f\", &{c_name}) != 1) {{ fputs(\"input error\\n\", stderr); exit(1); }}"),
			Type::F64 => format!("{indent}if (scanf(\"%lf\", &{c_name}) != 1) {{ fputs(\"input error\\n\", stderr); exit(1); }}"),
			Type::String => format!("{indent}{{ char _buffer[1024]; if (scanf(\"%1023s\", _buffer) != 1) {{ fputs(\"input error\\n\", stderr); exit(1); }} size_t _len = strlen(_buffer) + 1; char *_value = malloc(_len); if (_value == NULL) {{ fputs(\"out of memory\\n\", stderr); exit(1); }} memcpy(_value, _buffer, _len); {c_name} = _value; }}"),
			ty if ty.is_integer() => {
				let (signed, width) = match ty {
					Type::I8 => (true, "8"), Type::I16 => (true, "16"), Type::I32 => (true, "32"), Type::I64 => (true, "64"), Type::Isize => (true, "PTR"),
					Type::U8 => (false, "8"), Type::U16 => (false, "16"), Type::U32 => (false, "32"), Type::U64 => (false, "64"), Type::Usize => (false, "PTR"), _ => unreachable!(),
				};
				let macro_name = if signed { "SCNd" } else { "SCNu" };
				format!("{indent}if (scanf(\"%\" {macro_name}{width}, &{c_name}) != 1) {{ fputs(\"input error\\n\", stderr); exit(1); }}")
			}
			_ => unreachable!("input type is validated before C generation"),
		}
	}

	fn expr(&self, expr: &Expr) -> String {
		match &expr.kind {
			ExprKind::Int(value, ty) => c_int_literal(*value, *ty),
			ExprKind::Float(value, ty) => {
				let mut literal = value.to_string();
				if !literal.contains('.') && !literal.contains('e') && !literal.contains('E') { literal.push_str(".0"); }
				if *ty == Type::F32 { literal.push('f'); }
				literal
			}
			ExprKind::Bool(value) => value.to_string(), ExprKind::Char(value) => value.to_string(),
			ExprKind::String(value) => c_string(value), ExprKind::Name(name) => self.name_ref(name),
			ExprKind::Unary(op, inner) => match op {
				UnaryOp::Neg => format!("(-{})", self.expr(inner)),
				UnaryOp::Not => format!("(!{})", self.expr(inner)),
				UnaryOp::MutBorrow => format!("&{}", self.expr(inner)),
			},
			ExprKind::Binary(op, left, right) => {
				let lhs = self.expr(left); let rhs = self.expr(right);
				if *op == BinaryOp::Add && expr.ty == Some(Type::String) { return format!("eg_internal_string_concat({lhs}, {rhs})"); }
				if matches!(op, BinaryOp::Div | BinaryOp::Mod) { return format!("eg_internal_{}_{}({lhs}, {rhs})", if *op == BinaryOp::Div { "div" } else { "mod" }, type_tag(left.ty.unwrap())); }
				if matches!(op, BinaryOp::Eq | BinaryOp::Ne) && left.ty == Some(Type::String) {
					return format!("(strcmp({lhs}, {rhs}) {} 0)", if *op == BinaryOp::Eq { "==" } else { "!=" });
				}
				format!("({lhs} {} {rhs})", c_operator(*op))
			}
			ExprKind::Array(elements) => format!("{{{}}}", elements.iter().map(|element| self.expr(element)).collect::<Vec<_>>().join(", ")),
			ExprKind::Index(array, index) => {
				let ExprKind::Name(name) = &array.kind else { unreachable!("array base is validated before C generation") };
				let length = self.array_lengths.get(&(self.current_function.clone(), name.clone())).copied().unwrap_or(0);
				format!("{}[eg_internal_array_index((uintmax_t)({}), {length})]", c_var(name), self.expr(index))
			}
			ExprKind::Call(name, args) => {
				let params = self.signatures.get(name);
				let rendered = args.iter().enumerate().map(|(index, arg)| {
					let value = self.expr(arg);
					if params.and_then(|items| items.get(index)).is_some_and(|param| param.mode == ParamMode::MutBorrow) {
						if let ExprKind::Name(variable) = &arg.kind { format!("&{}", self.name_ref(variable)) } else { value }
					} else { value }
				}).collect::<Vec<_>>().join(", ");
				format!("{}({rendered})", c_fn(name))
			}
		}
	}

	fn name_ref(&self, name: &str) -> String {
		if self.mut_borrow_params.contains(name) { format!("(*{})", c_var(name)) } else { c_var(name) }
	}

	fn division_helper(&self, key: &str) -> String {
		let (operation, tag) = key.split_once('_').unwrap();
		let ty = type_from_tag(tag);
		let c = ty.c_type(); let fn_name = format!("eg_internal_{key}");
		let is_div = operation == "div";
		let op = if is_div { "/" } else { "%" };
		let err = if is_div { "division" } else { "remainder" };
		let check = if ty.is_float() { "b == 0".to_string() }
			else if ty.is_signed() { let min = if ty == Type::Isize { "INTPTR_MIN".to_string() } else { format!("INT{}_MIN", tag.trim_start_matches('i')) }; format!("b == 0 || (a == {min} && b == -1)") }
			else { "b == 0".to_string() };
		format!("static {c} {fn_name}({c} a, {c} b) {{\n    if ({check}) {{ fputs(\"{tag} {err} error\\n\", stderr); exit(1); }}\n    return a {op} b;\n}}")
	}
}

fn c_operator(op: BinaryOp) -> &'static str {
	match op { BinaryOp::Or => "||", BinaryOp::And => "&&", BinaryOp::Eq => "==", BinaryOp::Ne => "!=", BinaryOp::Lt => "<", BinaryOp::Le => "<=", BinaryOp::Gt => ">", BinaryOp::Ge => ">=", BinaryOp::Add => "+", BinaryOp::Sub => "-", BinaryOp::Mul => "*", BinaryOp::Div => "/", BinaryOp::Mod => "%" }
}

fn type_tag(ty: Type) -> &'static str {
	match ty { Type::I8 => "i8", Type::I16 => "i16", Type::I32 => "i32", Type::I64 => "i64", Type::Isize => "isize", Type::U8 => "u8", Type::U16 => "u16", Type::U32 => "u32", Type::U64 => "u64", Type::Usize => "usize", Type::F32 => "f32", Type::F64 => "f64", Type::Bool => "bool", Type::Char => "char", Type::String => "string", Type::Void => "void" }
}

fn type_from_tag(tag: &str) -> Type { Type::parse(tag).unwrap() }

fn c_fn(name: &str) -> String { if name == "main" { "main".into() } else { format!("eg_fn_{name}") } }
fn c_var(name: &str) -> String { format!("eg_var_{name}") }

fn c_decl(ty: Type, name: &str, mutable: bool) -> String {
	if ty == Type::String { format!("const char *{} {name}", if mutable { "" } else { "const" }) }
	else { format!("{}{} {name}", if mutable { "" } else { "const " }, ty.c_type()) }
}

fn c_param_decl(param: &Param) -> String {
	if param.mode == ParamMode::MutBorrow {
		let pointer_type = if param.ty == Type::String { "const char **".to_string() } else { format!("{} *", param.ty.c_type()) };
		format!("{pointer_type}{}", c_var(&param.name))
	} else {
		c_decl(param.ty, &c_var(&param.name), param.mutable_binding)
	}
}

fn c_int_literal(value: i128, ty: Type) -> String {
	let suffix = match ty {
		Type::U8 | Type::U16 | Type::U32 => "U", Type::U64 | Type::Usize => "ULL", Type::I64 | Type::Isize => "LL", _ => "",
	};
	format!("{value}{suffix}")
}

fn c_string(value: &str) -> String {
	let mut output = String::from("\"");
	for byte in value.as_bytes() { let _ = write!(output, "\\{byte:03o}"); }
	output.push('"'); output
}

const STRING_HELPER: &str = r#"typedef struct eg_string_node { char *value; struct eg_string_node *next; } eg_string_node;
static eg_string_node *eg_allocated_strings = NULL;
static bool eg_string_cleanup_registered = false;
static void eg_internal_free_strings(void) {
    eg_string_node *node = eg_allocated_strings;
    while (node != NULL) { eg_string_node *next = node->next; free(node->value); free(node); node = next; }
}
static const char *eg_internal_string_concat(const char *left, const char *right) {
    if (!eg_string_cleanup_registered) {
        if (atexit(eg_internal_free_strings) != 0) { fputs("cannot register string cleanup\n", stderr); exit(1); }
        eg_string_cleanup_registered = true;
    }
    size_t left_len = strlen(left), right_len = strlen(right);
    if (right_len == SIZE_MAX || left_len > SIZE_MAX - right_len - 1) { fputs("string too large\n", stderr); exit(1); }
    char *result = malloc(left_len + right_len + 1);
    if (result == NULL) { fputs("out of memory\n", stderr); exit(1); }
    memcpy(result, left, left_len); memcpy(result + left_len, right, right_len + 1);
    eg_string_node *node = malloc(sizeof *node);
    if (node == NULL) { free(result); fputs("out of memory\n", stderr); exit(1); }
    node->value = result; node->next = eg_allocated_strings; eg_allocated_strings = node;
    return result;
}"#;

const ARRAY_BOUNDS_HELPER: &str = r#"static size_t eg_internal_array_index(uintmax_t index, size_t length) {
	if (index >= (uintmax_t)length) { fputs("array index out of bounds\n", stderr); exit(1); }
	return (size_t)index;
}"#;

fn parse_and_check(source: &str) -> Result<Vec<Function>, CompileError> {
	let mut functions = Parser::new(source)?.parse()?;
	let mut names = HashMap::new();
	for function in &functions {
		if names.insert(function.name.clone(), ()).is_some() { return Err(CompileError { line: function.line, column: 1, message: format!("duplicate function {:?}", function.name) }); }
	}
	let mut checker = Checker::new(&functions); checker.check(&mut functions)?;
	Ok(functions)
}

fn check_source(source: &str) -> Result<(), CompileError> {
	parse_and_check(source).map(|_| ())
}

fn compile(source: &str) -> Result<String, CompileError> {
	let functions = parse_and_check(source)?;
	let mut generator = CGenerator::new(&functions);
	Ok(generator.generate(&functions))
}

struct Options { source: PathBuf, output: Option<PathBuf>, run: bool, emit_c_only: bool, check_only: bool }

fn usage() -> &'static str {
	"Usage: easygold <source.eg> [-o <executable>] [--run] [--emit-c-only] [--check]\n\nCompiles EasyGold to a sibling .c file, then calls GCC. --check runs parsing, type, ownership, and borrow checks only."
}

fn options() -> Result<Options, String> {
	let mut args = env::args().skip(1);
	let mut source = None; let mut output = None; let mut run = false; let mut emit_c_only = false; let mut check_only = false;
	while let Some(arg) = args.next() {
		match arg.as_str() {
			"-h" | "--help" => { println!("{}", usage()); process::exit(0); }
			"--run" => run = true,
			"--emit-c-only" => emit_c_only = true,
			"--check" | "check" => check_only = true,
			"-o" | "--output" => output = Some(PathBuf::from(args.next().ok_or("expected path after -o")?)),
			_ if arg.starts_with('-') => return Err(format!("unknown option {arg:?}\n{}", usage())),
			_ if source.is_none() => source = Some(PathBuf::from(arg)),
			_ => return Err(format!("unexpected argument {arg:?}\n{}", usage())),
		}
	}
	Ok(Options { source: source.ok_or_else(|| usage().to_string())?, output, run, emit_c_only, check_only })
}

fn run() -> Result<i32, String> {
	let options = options()?;
	let source = fs::read_to_string(&options.source).map_err(|e| format!("{}: {e}", options.source.display()))?;
	if options.check_only {
		check_source(&source).map_err(|e| format!("{}:{e}", options.source.display()))?;
		println!("Checked {} (syntax, types, ownership, and borrows are valid)", options.source.display());
		return Ok(0);
	}
	let c_source = compile(&source).map_err(|e| format!("{}:{e}", options.source.display()))?;
	let c_path = options.source.with_extension("c");
	fs::write(&c_path, c_source).map_err(|e| format!("{}: {e}", c_path.display()))?;
	if options.emit_c_only { println!("Generated {}", c_path.display()); return Ok(0); }
	let executable = options.output.unwrap_or_else(|| options.source.with_extension(""));
	let status = Command::new("gcc").args(["-std=c11", "-Wall", "-Wextra", "-fwrapv"]).arg(&c_path).arg("-o").arg(&executable).status()
		.map_err(|e| format!("could not invoke gcc: {e}"))?;
	if !status.success() { return Ok(status.code().unwrap_or(1)); }
	println!("Built {} (generated {})", executable.display(), c_path.display());
	if options.run {
		let executable_path = if executable.is_absolute() { executable } else { env::current_dir().map_err(|e| e.to_string())?.join(executable) };
		let status = Command::new(executable_path).status().map_err(|e| format!("could not run executable: {e}"))?;
		return Ok(status.code().unwrap_or(1));
	}
	Ok(0)
}

fn main() {
	match run() { Ok(code) => process::exit(code), Err(error) => { eprintln!("error: {error}"); process::exit(1); } }
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn compiles_current_space_syntax_and_for_updates() {
		let source = r#"
fn show value string -> void { print value; return; }
fn main -> i32 {
    message string = "count=" + "";
    i i32mu = 1;
    for i < 10; i * 2 {
        show message;
        print i;
    }
    return 0;
}
"#;
		let c = compile(source).expect("source should compile");
		assert!(c.contains("eg_internal_string_concat"));
		assert!(c.contains("eg_var_i = (eg_var_i * 2);"));
		assert!(c.contains("eg_fn_show(eg_var_message);"));
	}

	#[test]
	fn rejects_type_and_mutability_errors_before_c_generation() {
		let wrong_type = "fn main -> i32 { value i32 = true; return 0; }";
		assert!(compile(wrong_type).unwrap_err().message.contains("cannot initialize"));
		let immutable = "fn main -> i32 { value i32 = 1; value = 2; return 0; }";
		assert!(compile(immutable).unwrap_err().message.contains("immutable"));
	}

	#[test]
	fn generated_c_compiles_and_runs_with_gcc() {
		if Command::new("gcc").arg("--version").output().is_err() { return; }
		let source = r#"
fn main -> i32 {
    text string = "hello " + "rust";
    i i32mu = 1;
    for i <= 4; i + 1 {
        print i;
    }
    print text;
    return 0;
}
"#;
		let c = compile(source).expect("source should compile");
		let unique = format!("easygold-rust-test-{}", process::id());
		let dir = env::temp_dir().join(unique);
		fs::create_dir_all(&dir).unwrap();
		let c_path = dir.join("sample.c");
		let executable = dir.join("sample");
		fs::write(&c_path, c).unwrap();
		let build = Command::new("gcc").args(["-std=c11", "-Wall", "-Wextra", "-Werror"]).arg(&c_path).arg("-o").arg(&executable).output().unwrap();
		assert!(build.status.success(), "{}", String::from_utf8_lossy(&build.stderr));
		let run = Command::new(&executable).output().unwrap();
		assert!(run.status.success());
		assert_eq!(String::from_utf8_lossy(&run.stdout), "1\n2\n3\n4\nhello rust\n");
		let _ = fs::remove_dir_all(dir);
	}

	#[test]
	fn emits_valid_float_literal() {
		let source = "fn main -> i32 { ratio f32 = 1.0f32; print ratio; return 0; }";
		let c = compile(source).expect("source should compile");
		assert!(c.contains("= 1.0f;"));
	}

	#[test]
	fn ownership_example_passes_and_mutable_borrow_reaches_caller() {
		let source = r#"
fn read_str s string -> void { print s; }
fn append_ex s stringmu -> void { s = s + "!"; }
fn take_str s stringtak -> void { print s; }
fn main -> i32 {
    msg stringmu = "Hello EasyGold";
    read_str msg;
    append_ex msg;
    print msg;
    take_str msg;
    return 0;
}
"#;
		check_source(source).expect("valid borrow/move example should pass");
		let c = compile(source).expect("valid example should generate C");
		assert!(c.contains("const char **eg_var_s"));
		assert!(c.contains("eg_fn_append_ex(&eg_var_msg)"));
		if Command::new("gcc").arg("--version").output().is_err() { return; }
		let dir = env::temp_dir().join(format!("easygold-owner-{}", process::id()));
		fs::create_dir_all(&dir).unwrap();
		let c_path = dir.join("owner.c"); let executable = dir.join("owner");
		fs::write(&c_path, c).unwrap();
		let build = Command::new("gcc").args(["-std=c11", "-Wall", "-Wextra", "-Werror"]).arg(&c_path).arg("-o").arg(&executable).output().unwrap();
		assert!(build.status.success(), "{}", String::from_utf8_lossy(&build.stderr));
		let output = Command::new(&executable).output().unwrap();
		assert!(output.status.success());
		assert_eq!(String::from_utf8_lossy(&output.stdout), "Hello EasyGold\nHello EasyGold!\nHello EasyGold!\n");
		let _ = fs::remove_dir_all(dir);
	}

	#[test]
	fn reports_use_after_move_with_both_locations() {
		let source = "fn take s stringtak -> void {} fn main -> i32 { value stringmu = \"x\"; take value; print value; return 0; }";
		let error = check_source(source).unwrap_err();
		assert!(error.message.contains("UseAfterMove"), "{error}");
		assert!(error.message.contains("moved at"), "{error}");
		assert!(error.message.contains("used again here"), "{error}");
	}

	#[test]
	fn rejects_mutable_borrow_of_immutable_binding() {
		let source = "fn edit s stringmu -> void {} fn main -> i32 { value string = \"x\"; edit value; return 0; }";
		assert!(check_source(source).unwrap_err().message.contains("ImmutableBorrowAsMut"));
	}

	#[test]
	fn rejects_aliasing_mutable_borrows_and_move_aliases() {
		let mutable_alias = "fn pair a stringmu b stringmu -> void {} fn main -> i32 { value stringmu = \"x\"; pair value value; return 0; }";
		assert!(check_source(mutable_alias).unwrap_err().message.contains("AliasingConflict"));
		let move_alias = "fn pair a stringtak b string -> void {} fn main -> i32 { value stringmu = \"x\"; pair value value; return 0; }";
		assert!(check_source(move_alias).unwrap_err().message.contains("AliasingConflict"));
	}

	#[test]
	fn rejects_returning_a_borrowed_string() {
		let source = "fn identity value string -> string { return value; } fn main -> i32 { return 0; }";
		assert!(check_source(source).unwrap_err().message.contains("cannot return borrowed variable"));
	}

	#[test]
	fn moving_a_string_to_a_new_owner_invalidates_the_source() {
		let source = "fn main -> i32 { first stringmu = \"x\"; second string = first; print first; return 0; }";
		assert!(check_source(source).unwrap_err().message.contains("UseAfterMove"));
	}

	#[test]
	fn explicit_take_consumes_even_a_copy_scalar() {
		let source = "fn consume value i32tak -> void {} fn main -> i32 { number i32mu = 1; consume number; print number; return 0; }";
		assert!(check_source(source).unwrap_err().message.contains("UseAfterMove"));
	}

	#[test]
	fn mutable_borrow_supports_scalar_updates() {
		let source = "fn increment value i32mu -> void { value = value + 1; } fn main -> i32 { number i32mu = 4; increment number; print number; return 0; }";
		let c = compile(source).expect("mutable scalar borrow should compile");
		assert!(c.contains("int32_t *eg_var_value"));
		assert!(c.contains("eg_fn_increment(&eg_var_number)"));
	}

	#[test]
	fn input_requires_an_explicit_mutable_borrow() {
		let source = "fn main -> i32 { value i32mu = 0; input &mu value; print value; return 0; }";
		check_source(source).expect("explicit mutable input borrow should pass");
		let c = compile(source).expect("input should generate C");
		assert!(c.contains("scanf(\"%\" SCNd32, &eg_var_value)"));

		let direct_name = "fn main -> i32 { value i32mu = 0; input value; return 0; }";
		assert!(check_source(direct_name).unwrap_err().message.contains("explicit mutable borrow"));
		let old_spelling = "fn main -> i32 { value i32mu = 0; input &mut value; return 0; }";
		assert!(check_source(old_spelling).is_err());
		let immutable = "fn main -> i32 { value i32 = 0; input &mu value; return 0; }";
		assert!(check_source(immutable).unwrap_err().message.contains("ImmutableBorrowAsMut"));
	}

	#[test]
	fn input_reads_mutably_borrowed_scalar_at_runtime() {
		if Command::new("gcc").arg("--version").output().is_err() { return; }
		let source = "fn main -> i32 { value i32mu = 0; input &mu value; print value; return 0; }";
		let c = compile(source).expect("source should compile");
		let dir = env::temp_dir().join(format!("easygold-input-{}", process::id()));
		fs::create_dir_all(&dir).unwrap();
		let c_path = dir.join("input.c"); let executable = dir.join("input");
		fs::write(&c_path, c).unwrap();
		let build = Command::new("gcc").args(["-std=c11", "-Wall", "-Wextra", "-Werror"]).arg(&c_path).arg("-o").arg(&executable).output().unwrap();
		assert!(build.status.success(), "{}", String::from_utf8_lossy(&build.stderr));
		let mut child = Command::new(&executable).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
		child.stdin.take().unwrap().write_all(b"42\n").unwrap();
		let output = child.wait_with_output().unwrap();
		assert!(output.status.success());
		assert_eq!(String::from_utf8_lossy(&output.stdout), "42\n");
		let _ = fs::remove_dir_all(dir);
	}

	#[test]
	fn arrays_compile_index_mutate_and_run() {
		if Command::new("gcc").arg("--version").output().is_err() { return; }
		let source = r#"
fn main -> i32 {
    values i32mu[] = [10, 20, 30];
    print values[1];
    values[1] = 42;
    print values[1];
    print values[2];
    return 0;
}
"#;
		let c = compile(source).expect("fixed-size arrays should compile");
		assert!(c.contains("int32_t eg_var_values[3] = {10, 20, 30};"));
		assert!(c.contains("eg_internal_array_index"));
		let dir = env::temp_dir().join(format!("easygold-array-{}", process::id()));
		fs::create_dir_all(&dir).unwrap();
		let c_path = dir.join("array.c"); let executable = dir.join("array");
		fs::write(&c_path, c).unwrap();
		let build = Command::new("gcc").args(["-std=c11", "-Wall", "-Wextra", "-Werror"]).arg(&c_path).arg("-o").arg(&executable).output().unwrap();
		assert!(build.status.success(), "{}", String::from_utf8_lossy(&build.stderr));
		let output = Command::new(&executable).output().unwrap();
		assert!(output.status.success());
		assert_eq!(String::from_utf8_lossy(&output.stdout), "20\n42\n30\n");
		let _ = fs::remove_dir_all(dir);
	}

	#[test]
	fn rejects_bad_array_types_immutability_and_constant_bounds() {
		let mixed = "fn main -> i32 { values i32[] = [1, true]; return 0; }";
		assert!(check_source(mixed).unwrap_err().message.contains("array element type mismatch"));
		let immutable = "fn main -> i32 { values i32[] = [1, 2]; values[0] = 3; return 0; }";
		assert!(check_source(immutable).unwrap_err().message.contains("immutable array"));
		let out_of_bounds = "fn main -> i32 { values i32[] = [1, 2]; print values[2]; return 0; }";
		assert!(check_source(out_of_bounds).unwrap_err().message.contains("outside valid range"));
		let empty = "fn main -> i32 { values i32[] = []; return 0; }";
		assert!(check_source(empty).unwrap_err().message.contains("empty array"));
	}

	#[test]
	fn dynamic_array_index_gets_runtime_bounds_check() {
		if Command::new("gcc").arg("--version").output().is_err() { return; }
		let source = "fn get index i32 -> i32 { values i32[] = [5, 6]; return values[index]; } fn main -> i32 { print get 2; return 0; }";
		let c = compile(source).expect("dynamic index compiles and is checked at runtime");
		let dir = env::temp_dir().join(format!("easygold-array-bounds-{}", process::id()));
		fs::create_dir_all(&dir).unwrap();
		let c_path = dir.join("bounds.c"); let executable = dir.join("bounds");
		fs::write(&c_path, c).unwrap();
		let build = Command::new("gcc").args(["-std=c11", "-Wall", "-Wextra", "-Werror"]).arg(&c_path).arg("-o").arg(&executable).output().unwrap();
		assert!(build.status.success(), "{}", String::from_utf8_lossy(&build.stderr));
		let output = Command::new(&executable).output().unwrap();
		assert!(!output.status.success());
		assert!(String::from_utf8_lossy(&output.stderr).contains("array index out of bounds"));
		let _ = fs::remove_dir_all(dir);
	}

	#[test]
	fn array_bounds_are_kept_separate_for_each_function() {
		let source = "fn first -> i32 { values i32[] = [1]; return values[0]; } fn second -> i32 { values i32[] = [2, 3, 4]; return values[2]; } fn main -> i32 { print first; print second; return 0; }";
		let c = compile(source).expect("same local name with different array lengths should compile");
		assert!(c.contains("eg_fn_first(void)"));
		assert!(c.contains("eg_fn_second(void)"));
		assert!(c.contains("int32_t eg_var_values[1] = {1};"));
		assert!(c.contains("int32_t eg_var_values[3] = {2, 3, 4};"));
	}
}