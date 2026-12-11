//! 語法解析：依照 EasyGold 文法規則，將 token 序列建立為 AST。

use crate::ast::{BinaryOp, Expr, ExprKind, Function, Param, ParamMode, Program, Stmt, StmtKind, StructDef, Type, UnaryOp, Update};
use crate::token::{decode_literal, is_identifier, tokenize, Token};
use crate::error::CompileError;
use std::collections::HashMap;

pub(crate) fn parse_parameter_type(token: &Token) -> Result<(&str, ParamMode), CompileError> {
	if let Some(base) = token.text.strip_suffix("tak") {
		if !base.is_empty() && (Type::parse(base).is_some() || is_identifier(base)) {
			return Ok((base, ParamMode::Take));
		}
	}
	if let Some(base) = token.text.strip_suffix("mu") {
		if !base.is_empty() && (Type::parse(base).is_some() || is_identifier(base)) {
			return Ok((base, ParamMode::MutBorrow));
		}
	}
	if Type::parse(&token.text).is_some() || is_identifier(&token.text) {
		return Ok((&token.text, ParamMode::Borrow));
	}
	Err(CompileError::new(token, format!("unknown type or invalid modifier in {:?}; use a base type optionally followed immediately by `mu` or `tak`", token.text)))
}

pub(crate) fn resolve_type_name(name: &str) -> Type {
	Type::parse(name).unwrap_or_else(|| Type::Struct(name.to_string()))
}

/// 語法解析器：負責將 token 序列轉成 AST。
pub(crate) struct Parser {
	tokens: Vec<Token>,
	index: usize,
	arities: HashMap<String, usize>,
}

impl Parser {
	pub(crate) fn new(source: &str) -> Result<Self, CompileError> {
		let tokens = tokenize(source)?;
		let arities = Self::collect_arities(&tokens);
		Ok(Self { tokens, index: 0, arities })
	}

	fn collect_arities(tokens: &[Token]) -> HashMap<String, usize> {
		let mut arities = HashMap::from([(String::from("print"), 1), (String::from("input"), 1)]);
		// usstd 引入的標準庫函式也要有 arity，無括號呼叫才解析得起來
		let mut i = 0;
		while i + 1 < tokens.len() {
			if tokens[i].text == "usstd" && is_identifier(&tokens[i + 1].text) {
				if let Some(lib) = crate::stdlib_registry::find_lib(&tokens[i + 1].text) {
					for f in lib.functions {
						arities.insert(f.name.to_string(), f.params.len());
					}
				}
			}
			i += 1;
		}
		i = 0;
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
				// Accept built-in types or identifiers (struct names)
				if base.is_empty() || base == "void" { break; }
				if Type::parse(base).is_none() && !is_identifier(base) { break; }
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

	pub(crate) fn parse(mut self) -> Result<Program, CompileError> {
		let mut usstds = Vec::new();
		let mut structs = Vec::new();
		let mut functions = Vec::new();
		while self.current().text != "<eof>" {
			if self.current().text == "usstd" {
				usstds.push(self.usstd_directive()?);
			} else if self.current().text == "struct" {
				structs.push(self.struct_def()?);
			} else {
				functions.push(self.function()?);
			}
		}
		if functions.is_empty() { return Err(CompileError::new(self.current(), "expected at least one function")); }
		Ok(Program { usstds, structs, functions })
	}

	fn usstd_directive(&mut self) -> Result<String, CompileError> {
		self.expect("usstd")?;
		let name = self.identifier()?.text;
		self.expect(";")?;
		Ok(name)
	}

	fn struct_def(&mut self) -> Result<StructDef, CompileError> {
		let start = self.expect("struct")?;
		let name = self.identifier()?.text;
		self.expect("{")?;
		let mut fields = Vec::new();
		let mut seen = std::collections::HashSet::new();
		while self.current().text != "}" && self.current().text != "<eof>" {
			let field_name = self.identifier()?.text;
			if !seen.insert(field_name.clone()) {
				return Err(CompileError::new(self.current(), format!("duplicate field {field_name:?} in struct {name:?}")));
			}
			let type_token = self.identifier()?;
			let (base, _) = parse_parameter_type(&type_token)?;
			// MVP: reject nested struct / array fields at parse for now? No, leave to checker
			let ty = resolve_type_name(base);
			self.expect(";")?;
			fields.push((field_name, ty));
		}
		self.expect("}")?;
		Ok(StructDef { name, fields, line: start.line })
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
			let ty = resolve_type_name(base);
			if ty == Type::Void { return Err(CompileError::new(&type_token, format!("invalid parameter type {:?}", type_token.text))); }
			let mode = if mutable && mode == ParamMode::Borrow { ParamMode::MutBorrow } else { mode };
			params.push(Param { name: param.text, ty, mode, mutable_binding: mutable || mode.mutable_binding() });
			if self.accept(",") { continue; }
			if parenthesized && self.current().text != ")" { return Err(CompileError::new(self.current(), "expected ',' or ')' after parameter")); }
		}
		if parenthesized { self.expect(")")?; }
		self.expect("->")?;
		let return_token = self.identifier()?;
		let return_type = resolve_type_name(&return_token.text);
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
		if start.text == "return" { return self.return_statement(start); }
		if start.text == "if" { return self.if_statement(start); }
		if start.text == "while" { return self.while_statement(start); }
		if start.text == "for" { return self.for_statement(start); }
		if is_identifier(&start.text) && !["print", "input"].contains(&start.text.as_str()) {
			return self.named_statement(start);
		}
		self.call_statement(start)
	}

	fn named_statement(&mut self, start: Token) -> Result<Stmt, CompileError> {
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
			if (Type::parse(base).is_some() || is_identifier(base)) && self.peek(2).text == "=" {
				let name = self.take().text;
				let type_token = self.take();
				let base = type_token.text.strip_suffix("tak").or_else(|| type_token.text.strip_suffix("mu")).unwrap_or(&type_token.text);
				let ty = resolve_type_name(base);
				if ty == Type::Void { return Err(CompileError::new(&start, "variables cannot have type void")); }
				self.expect("=")?;
				let value = self.expression(1)?;
				self.expect(";")?;
				return Ok(Stmt { kind: StmtKind::Let { name, ty, mutable, array_len: None, value }, token: start });
			}
			if self.peek(1).text == "=" {
				let name = self.take().text; self.take();
				let value = self.expression(1)?; self.expect(";")?;
				return Ok(Stmt { kind: StmtKind::Assign { name, value }, token: start });
			}
			if self.peek(1).text == "." {
				// field assignment: p.x = ...  or chained a.b.c =
				let mut target = Expr { kind: ExprKind::Name(self.take().text), token: start.clone(), ty: None };
				while self.accept(".") {
					let field = self.identifier()?;
					target = Expr { kind: ExprKind::FieldAccess { target: Box::new(target), field: field.text.clone() }, token: field, ty: None };
				}
				if self.accept("=") {
					let value = self.expression(1)?;
					self.expect(";")?;
					return Ok(Stmt { kind: StmtKind::AssignField { target, value }, token: start });
				}
				return Err(CompileError::new(&start, "field access is only allowed in expressions or assignments"));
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
		}
		self.call_statement(start)
	}

	fn return_statement(&mut self, start: Token) -> Result<Stmt, CompileError> {
		self.expect("return")?;
		let value = if self.current().text == ";" { None } else { Some(self.expression(1)?) };
		self.expect(";")?;
		Ok(Stmt { kind: StmtKind::Return(value), token: start })
	}

	fn if_statement(&mut self, start: Token) -> Result<Stmt, CompileError> {
		self.expect("if")?;
		let condition = self.condition()?;
		let yes = self.block()?;
		let no = if self.accept("else") {
			if self.current().text == "if" { vec![self.statement()?] } else { self.block()? }
		} else { Vec::new() };
		Ok(Stmt { kind: StmtKind::If { condition, yes, no }, token: start })
	}

	fn while_statement(&mut self, start: Token) -> Result<Stmt, CompileError> {
		self.expect("while")?;
		let condition = self.condition()?;
		let body = self.block()?;
		Ok(Stmt { kind: StmtKind::While { condition, body, update: None, update_target: None }, token: start })
	}

	fn for_statement(&mut self, start: Token) -> Result<Stmt, CompileError> {
		self.expect("for")?;
		let condition = self.expression(1)?;
		self.expect(";")?;
		let update = if is_identifier(&self.current().text) && self.peek(1).text == "=" {
			let target = self.take(); self.take();
			Update::Assign(target.text.clone(), self.expression(1)?, target)
		} else { Update::Value(self.expression(1)?) };
		let body = self.block()?;
		Ok(Stmt { kind: StmtKind::While { condition, body, update: Some(update), update_target: None }, token: start })
	}

	fn call_statement(&mut self, start: Token) -> Result<Stmt, CompileError> {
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
			if self.accept(".") {
				let field = self.identifier()?;
				left = Expr { kind: ExprKind::FieldAccess { target: Box::new(left), field: field.text.clone() }, token: field, ty: None };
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
		match token.text.as_str() {
			"!" => self.unary_expression(token, UnaryOp::Not),
			"-" => self.unary_expression(token, UnaryOp::Neg),
			"&" => self.mutable_borrow_expression(token),
			"[" => self.array_literal(token),
			"(" => self.grouped_expression(),
			"true" | "false" => self.boolean_literal(),
			_ if token.text.starts_with('"') => self.string_literal(),
			_ if token.text.starts_with('\'') => self.character_literal(),
			_ if token.text.as_bytes().first().is_some_and(u8::is_ascii_digit) => self.number_literal(),
			_ if is_identifier(&token.text) => self.identifier_expression(),
			_ => Err(CompileError::new(&token, format!("expected expression, found {:?}", token.text))),
		}
	}

	fn unary_expression(&mut self, token: Token, operator: UnaryOp) -> Result<Expr, CompileError> {
		self.take();
		let operand = self.expression(7)?;
		Ok(Expr { kind: ExprKind::Unary(operator, Box::new(operand)), token, ty: None })
	}

	fn mutable_borrow_expression(&mut self, token: Token) -> Result<Expr, CompileError> {
		self.expect("&")?;
		self.expect("mu")?;
		let name = self.identifier()?;
		let value = Expr { kind: ExprKind::Name(name.text.clone()), token: name, ty: None };
		Ok(Expr { kind: ExprKind::Unary(UnaryOp::MutBorrow, Box::new(value)), token, ty: None })
	}

	fn array_literal(&mut self, token: Token) -> Result<Expr, CompileError> {
		self.expect("[")?;
		let mut elements = Vec::new();
		if self.current().text != "]" {
			loop {
				elements.push(self.expression(1)?);
				if !self.accept(",") { break; }
				if self.current().text == "]" { break; }
			}
		}
		self.expect("]")?;
		Ok(Expr { kind: ExprKind::Array(elements), token, ty: None })
	}

	fn grouped_expression(&mut self) -> Result<Expr, CompileError> {
		self.expect("(")?;
		let expression = self.expression(1)?;
		self.expect(")")?;
		Ok(expression)
	}

	fn boolean_literal(&mut self) -> Result<Expr, CompileError> {
		let token = self.take();
		Ok(Expr { kind: ExprKind::Bool(token.text == "true"), token, ty: None })
	}

	fn string_literal(&mut self) -> Result<Expr, CompileError> {
		let token = self.take();
		let value = decode_literal(&token)?;
		if value.contains('\0') { return Err(CompileError::new(&token, "string literals cannot contain NUL")); }
		Ok(Expr { kind: ExprKind::String(value), token, ty: None })
	}

	fn character_literal(&mut self) -> Result<Expr, CompileError> {
		let token = self.take();
		let value = decode_literal(&token)?;
		if value.len() != 1 || !value.is_ascii() { return Err(CompileError::new(&token, "char must be exactly one ASCII byte")); }
		Ok(Expr { kind: ExprKind::Char(value.as_bytes()[0]), token, ty: None })
	}

	fn number_literal(&mut self) -> Result<Expr, CompileError> {
		let token = self.take();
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
		Ok(Expr { kind: ExprKind::Int(value, ty), token, ty: None })
	}

	fn identifier_expression(&mut self) -> Result<Expr, CompileError> {
		let token = self.take();
		let name = token.text.clone();
		if self.accept("(") {
			let mut args = Vec::new();
			if self.current().text != ")" { loop { args.push(self.expression(1)?); if !self.accept(",") { break; } } }
			self.expect(")")?;
			return Ok(Expr { kind: ExprKind::Call(name, args), token, ty: None });
		}
		// Struct init: Name { field = expr, ... }
		// Distinguish from block by requiring `field =` after `{`
		if self.current().text == "{" && is_identifier(&self.peek(1).text) && self.peek(2).text == "=" {
			self.take(); // {
			let mut fields = Vec::new();
			if self.current().text != "}" {
				loop {
					let field = self.identifier()?.text;
					self.expect("=")?;
					let value = self.expression(1)?;
					fields.push((field, value));
					if !self.accept(",") { break; }
					if self.current().text == "}" { break; }
				}
			}
			self.expect("}")?;
			return Ok(Expr { kind: ExprKind::StructInit { name, fields }, token, ty: None });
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
		Ok(Expr { kind: ExprKind::Name(name), token, ty: None })
	}
}

pub(crate) fn starts_expression(token: &Token) -> bool {
	token.text == "(" || token.text == "!" || token.text == "-" || token.text == "&" || token.text == "[" || token.text == "true" || token.text == "false"
		|| token.text.starts_with('"') || token.text.starts_with('\'')
		|| token.text.as_bytes().first().is_some_and(u8::is_ascii_digit)
		|| (is_identifier(&token.text) && !["else", "return", "if", "while", "for"].contains(&token.text.as_str()))
}

pub(crate) fn binary_operator(text: &str) -> Option<(BinaryOp, u8)> {
	Some(match text {
		"||" => (BinaryOp::Or, 1), "&&" => (BinaryOp::And, 2), "==" => (BinaryOp::Eq, 3), "!=" => (BinaryOp::Ne, 3),
		"<" => (BinaryOp::Lt, 4), "<=" => (BinaryOp::Le, 4), ">" => (BinaryOp::Gt, 4), ">=" => (BinaryOp::Ge, 4),
		"+" => (BinaryOp::Add, 5), "-" => (BinaryOp::Sub, 5), "*" => (BinaryOp::Mul, 6),
		"/" => (BinaryOp::Div, 6), "%" => (BinaryOp::Mod, 6), _ => return None,
	})
}
