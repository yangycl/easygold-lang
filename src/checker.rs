//! 語意檢查：處理型別、名稱、所有權、借用與陣列索引安全性。

use crate::ast::{BinaryOp, Expr, ExprKind, Function, Param, ParamMode, Program, Stmt, StmtKind, StructDef, Type, UnaryOp, Update};
use crate::parser::Parser;
use crate::error::CompileError;
use crate::stdlib_registry::{self, std_fn_params};
use std::collections::HashMap;

#[derive(Clone, Debug)]
pub(crate) enum OwnershipState {
	Owned,
	MutableOwned,
	Borrowed,
	MutBorrowed,
	Moved(crate::token::Token),
}

#[derive(Clone, Debug)]
pub(crate) struct VariableInfo {
	pub(crate) ty: Type,
	pub(crate) state: OwnershipState,
	pub(crate) array_len: Option<usize>,
}

impl VariableInfo {
	pub(crate) fn mutable(&self) -> bool { matches!(self.state, OwnershipState::MutableOwned | OwnershipState::MutBorrowed) }
}

pub(crate) struct Checker {
	functions: HashMap<String, (Vec<Param>, Type)>,
	structs: HashMap<String, StructDef>,
	scopes: Vec<HashMap<String, VariableInfo>>,
	return_type: Type,
}

impl Checker {
	pub(crate) fn new(program: &Program) -> Self {
		let mut signatures: HashMap<String, (Vec<Param>, Type)> = program
			.functions
			.iter()
			.map(|f| (f.name.clone(), (f.params.clone(), f.return_type.clone())))
			.collect();
		// 註冊 usstd 引入的標準庫函式，供呼叫檢查使用
		for lib_name in &program.usstds {
			if let Some(lib) = stdlib_registry::find_lib(lib_name) {
				for f in lib.functions {
					signatures
						.entry(f.name.to_string())
						.or_insert_with(|| (std_fn_params(f), f.return_type.clone()));
				}
			}
		}
		let structs = program.structs.iter().map(|s| (s.name.clone(), s.clone())).collect();
		Self { functions: signatures, structs, scopes: Vec::new(), return_type: Type::Void }
	}

	pub(crate) fn check(&mut self, functions: &mut [Function]) -> Result<(), CompileError> {
		let main = self.functions.get("main").ok_or_else(|| CompileError::global("missing entry point `fn main -> i32`"))?;
		if !main.0.is_empty() || main.1 != Type::I32 { return Err(CompileError::global("main must have signature `fn main -> i32`")); }
		for function in functions {
			if function.name == "print" || function.name == "input" {
				return Err(CompileError { line: function.line, column: 1, message: format!("function name {:?} is reserved", function.name) });
			}
			self.return_type = function.return_type.clone();
			self.scopes = vec![HashMap::new()];
			for param in &function.params {
				let state = match param.mode {
					ParamMode::Borrow => OwnershipState::Borrowed,
					ParamMode::MutBorrow => OwnershipState::MutBorrowed,
					ParamMode::Take if param.mutable_binding => OwnershipState::MutableOwned,
					ParamMode::Take => OwnershipState::Owned,
				};
				if self.scopes[0].insert(param.name.clone(), VariableInfo { ty: param.ty.clone(), state, array_len: None }).is_some() {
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

	fn fail(token: &crate::token::Token, message: impl Into<String>) -> CompileError { CompileError::new(token, message) }
	fn lookup(&self, name: &str, token: &crate::token::Token) -> Result<VariableInfo, CompileError> {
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

	fn consume_name(&mut self, name: &str, token: &crate::token::Token) -> Result<(), CompileError> {
		let info = self.lookup(name, token)?;
		if matches!(info.state, OwnershipState::Borrowed | OwnershipState::MutBorrowed) {
			return Err(Self::fail(token, format!("cannot move borrowed variable {name:?}; it is owned by the caller")));
		}
		if let Some(variable) = self.variable_mut(name) { variable.state = OwnershipState::Moved(token.clone()); }
		Ok(())
	}

	fn check_call(&mut self, call_name: &str, args: &mut [Expr], call_token: &crate::token::Token, allow_void: bool) -> Result<Type, CompileError> {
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
				self.scopes.last_mut().unwrap().insert(name.clone(), VariableInfo { ty: ty.clone(), state, array_len: *array_len }); Ok(false)
			}
			StmtKind::Assign { name, value } => {
				let info = self.lookup(name, &stmt.token)?;
				if !info.mutable() { return Err(Self::fail(&stmt.token, format!("cannot assign immutable variable {name:?}; add `mu` to its type"))); }
				if matches!(value.kind, ExprKind::Array(_)) { return Err(Self::fail(&value.token, "array literals can only initialize array variables")); }
				let actual = self.check_expr(value, false)?;
				if actual != info.ty { return Err(Self::fail(&stmt.token, format!("cannot assign {actual:?} to {:?}", info.ty))); }
				if info.ty == Type::String {
					if let ExprKind::Name(source) = &value.kind { if source != name { self.consume_name(source, &value.token)?; } }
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
					None if self.return_type.clone() != Type::Void => return Err(Self::fail(&stmt.token, format!("expected {:?} return value", self.return_type.clone()))),
					Some(_) if self.return_type.clone() == Type::Void => return Err(Self::fail(&stmt.token, "void function cannot return a value")),
					Some(expr) => {
						if matches!(expr.kind, ExprKind::Array(_)) { return Err(Self::fail(&expr.token, "arrays cannot be returned yet")); }
						let actual = self.check_expr(expr, false)?;
						if actual != self.return_type.clone() { return Err(Self::fail(&stmt.token, format!("expected {:?}, found {actual:?}", self.return_type.clone()))); }
						if self.return_type.clone() == Type::String {
							if let ExprKind::Name(name) = &expr.kind {
								let info = self.lookup(name, &expr.token)?;
								if matches!(info.state, OwnershipState::Borrowed | OwnershipState::MutBorrowed) { return Err(Self::fail(&expr.token, format!("cannot return borrowed variable {name:?}; this would outlive its owner"))); }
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
					let control_type = control.ty.clone();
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
						let ExprKind::Unary(UnaryOp::MutBorrow, value) = &mut args[0].kind else { return Err(Self::fail(&args[0].token, "input requires an explicit mutable borrow: `input &mu variable;`")); };
						let ExprKind::Name(variable_name) = &value.kind else { return Err(Self::fail(&value.token, "input can mutably borrow only a named variable")); };
						let info = self.lookup(variable_name, &value.token)?;
						if !info.mutable() { return Err(Self::fail(&value.token, format!("ImmutableBorrowAsMut: input cannot mutably borrow immutable variable {variable_name:?}"))); }
						if info.ty == Type::Void { return Err(Self::fail(&value.token, "input cannot read a void value")); }
						value.ty = Some(info.ty.clone()); args[0].ty = Some(info.ty); expr.ty = Some(Type::Void);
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
			StmtKind::AssignField { target, value } => {
				// Ensure the root of the field path is a mutable variable
				fn root_name(expr: &Expr) -> Option<&str> {
					match &expr.kind {
						ExprKind::Name(n) => Some(n.as_str()),
						ExprKind::FieldAccess { target, .. } => root_name(target),
						_ => None,
					}
				}
				let Some(root) = root_name(target) else {
					return Err(Self::fail(&stmt.token, "field assignment target must start with a variable"));
				};
				let info = self.lookup(root, &stmt.token)?;
				if !info.mutable() {
					return Err(Self::fail(&stmt.token, format!("cannot modify field of immutable variable {root:?}; add `mu` to its type")));
				}
				let field_ty = self.check_expr(target, false)?;
				let actual = self.check_expr(value, false)?;
				if actual != field_ty {
					return Err(Self::fail(&stmt.token, format!("cannot assign {actual:?} to field of type {field_ty:?}")));
				}
				Ok(false)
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
				ty.clone()
			}
			ExprKind::Float(value, ty) => { if *ty == Type::F32 && value.abs() > f32::MAX as f64 { return Err(Self::fail(&expr.token, "float outside f32 range")); } ty.clone() }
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
				if !element_type.is_numeric() && !matches!(element_type, Type::Bool | Type::Char) { return Err(Self::fail(&first.token, "arrays currently support only Copy scalar element types")); }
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
						if operand_type.is_signed() && -*value >= operand_type.int_limits().unwrap().0 { *value = -*value; operand_type.clone() }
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
			ExprKind::StructInit { name, fields } => {
				let sdef = self.structs.get(name).cloned().ok_or_else(|| Self::fail(&expr.token, format!("unknown struct type {name:?}")))?;
				let mut provided: HashMap<String, ()> = HashMap::new();
				for (fname, fexpr) in fields.iter_mut() {
					if provided.insert(fname.clone(), ()).is_some() {
						return Err(Self::fail(&fexpr.token, format!("duplicate field {fname:?} in struct initializer")));
					}
					let expected = sdef.fields.iter().find(|(n, _)| n == fname).map(|(_, t)| t.clone())
						.ok_or_else(|| Self::fail(&fexpr.token, format!("unknown field {fname:?} for struct {name:?}")))?;
					let actual = self.check_expr(fexpr, false)?;
					if actual != expected {
						return Err(Self::fail(&fexpr.token, format!("field {fname:?} expects {:?}, found {actual:?}", expected)));
					}
				}
				for (fname, _) in &sdef.fields {
					if !provided.contains_key(fname) {
						return Err(Self::fail(&expr.token, format!("missing field {fname:?} in struct {name:?} initializer")));
					}
				}
				Type::Struct(name.clone())
			}
			ExprKind::FieldAccess { target, field } => {
				let target_ty = self.check_expr(target, false)?;
				match &target_ty {
					Type::Struct(sname) => {
						let sdef = self.structs.get(sname).cloned().ok_or_else(|| Self::fail(&expr.token, format!("unknown struct type {sname:?}")))?;
						sdef.fields.iter().find(|(n, _)| n == field).map(|(_, t)| t.clone())
							.ok_or_else(|| Self::fail(&expr.token, format!("struct {sname:?} has no field {field:?}")))?
					}
					_ => return Err(Self::fail(&expr.token, format!("cannot access field {field:?} on non-struct type"))),
				}
			}
		};
		expr.ty = Some(ty.clone()); Ok(ty)
	}
}

pub(crate) fn parse_and_check(source: &str) -> Result<Program, CompileError> {
	let mut program = Parser::new(source)?.parse()?;
	// usstd: 檢查庫名是否存在、是否重複
	let mut seen_libs = HashMap::new();
	for lib_name in &program.usstds {
		if seen_libs.insert(lib_name.clone(), ()).is_some() {
			return Err(CompileError::global(format!("duplicate usstd {lib_name:?}")));
		}
		if stdlib_registry::find_lib(lib_name).is_none() {
			let known = stdlib_registry::all_lib_names().join(", ");
			return Err(CompileError::global(format!(
				"unknown standard library {lib_name:?}; known: [{known}]"
			)));
		}
	}
	// Pass 1: register structs
	let mut struct_names = HashMap::new();
	for sdef in &program.structs {
		if struct_names.insert(sdef.name.clone(), ()).is_some() {
			return Err(CompileError { line: sdef.line, column: 1, message: format!("duplicate struct {:?}", sdef.name) });
		}
		let mut field_names = HashMap::new();
		for (fname, fty) in &sdef.fields {
			if field_names.insert(fname.clone(), ()).is_some() {
				return Err(CompileError { line: sdef.line, column: 1, message: format!("duplicate field {fname:?} in struct {:?}", sdef.name) });
			}
			// MVP: reject nested struct and array fields
			if matches!(fty, Type::Struct(_)) {
				return Err(CompileError { line: sdef.line, column: 1, message: format!("nested struct fields are not supported yet (field {fname:?} in {:?})", sdef.name) });
			}
		}
	}
	let mut names = HashMap::new();
	for function in &program.functions {
		if names.insert(function.name.clone(), ()).is_some() { return Err(CompileError { line: function.line, column: 1, message: format!("duplicate function {:?}", function.name) }); }
	}
	// 使用者函式不可與已 usstd 的標準庫函式同名
	for lib_name in &program.usstds {
		if let Some(lib) = stdlib_registry::find_lib(lib_name) {
			for f in lib.functions {
				if names.contains_key(f.name) {
					return Err(CompileError::global(format!(
						"function {:?} conflicts with standard library `{lib_name}`",
						f.name
					)));
				}
			}
		}
	}
	let mut checker = Checker::new(&program);
	checker.check(&mut program.functions)?;
	Ok(program)
}

pub(crate) fn check_source(source: &str) -> Result<(), CompileError> {
	parse_and_check(source).map(|_| ())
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
