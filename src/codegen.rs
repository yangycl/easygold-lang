//! C 程式碼產生：走訪已檢查的 AST，輸出 C 原始碼與執行期安全輔助函式。

use crate::ast::{BinaryOp, Expr, ExprKind, Function, Param, ParamMode, Program, Stmt, StmtKind, StructDef, Type, UnaryOp, Update};
use crate::checker::parse_and_check;
use crate::error::CompileError;
use crate::stdlib_registry::{self, std_fn_params};
use std::collections::{HashMap, HashSet};
use std::fmt::Write as FmtWrite;

pub(crate) struct CGenerator {
	needs_concat: bool,
	needs_bounds_check: bool,
	helpers: Vec<String>,
	signatures: HashMap<String, Vec<Param>>,
	/// EasyGold 函式名 → C 符號（標準庫用，例如 println → eg_println）
	std_c_names: HashMap<String, String>,
	usstds: Vec<String>,
	structs: Vec<StructDef>,
	mut_borrow_params: HashSet<String>,
	struct_ptr_params: HashSet<String>,
	array_lengths: HashMap<String, usize>,
}

impl CGenerator {
	pub(crate) fn new(program: &Program) -> Self {
		let mut signatures: HashMap<String, Vec<Param>> = program
			.functions
			.iter()
			.map(|f| (f.name.clone(), f.params.clone()))
			.collect();
		let mut std_c_names = HashMap::new();
		for lib_name in &program.usstds {
			if let Some(lib) = stdlib_registry::find_lib(lib_name) {
				for f in lib.functions {
					signatures
						.entry(f.name.to_string())
						.or_insert_with(|| std_fn_params(f));
					std_c_names.insert(f.name.to_string(), f.c_name.to_string());
				}
			}
		}
		let mut generator = Self {
			needs_concat: false,
			needs_bounds_check: false,
			helpers: Vec::new(),
			signatures,
			std_c_names,
			usstds: program.usstds.clone(),
			structs: program.structs.clone(),
			mut_borrow_params: HashSet::new(),
			struct_ptr_params: HashSet::new(),
			array_lengths: HashMap::new(),
		};
		for function in &program.functions { for statement in &function.body { generator.scan_stmt(statement); } }
		generator
	}

	fn scan_stmt(&mut self, stmt: &Stmt) {
		match &stmt.kind {
			StmtKind::Let { name, array_len, value, .. } => {
				if let Some(length) = array_len {
					self.needs_bounds_check = true;
					self.array_lengths.insert(name.clone(), *length);
				}
				self.scan_expr(value);
			}
			StmtKind::Assign { value, .. } => self.scan_expr(value),
			StmtKind::AssignIndex { name, index, value } => {
				self.needs_bounds_check = true;
				self.array_lengths.entry(name.clone()).or_insert(0);
				self.scan_expr(index); self.scan_expr(value);
			}
			StmtKind::Return(value) => if let Some(value) = value { self.scan_expr(value); },
			StmtKind::Call(expr) => self.scan_expr(expr),
			StmtKind::If { condition, yes, no } => { self.scan_expr(condition); for s in yes.iter().chain(no) { self.scan_stmt(s); } },
			StmtKind::While { condition, body, update, .. } => {
				self.scan_expr(condition); for s in body { self.scan_stmt(s); }
				if let Some(update) = update { match update { Update::Assign(_, e, _) | Update::Value(e) => self.scan_expr(e) } }
			}
			StmtKind::AssignField { target, value } => {
				self.scan_expr(target); self.scan_expr(value);
			}
		}
	}

	fn scan_expr(&mut self, expr: &Expr) {
		match &expr.kind {
			ExprKind::Binary(op, left, right) => {
				if *op == BinaryOp::Add && expr.ty == Some(Type::String) { self.needs_concat = true; }
				if matches!(op, BinaryOp::Div | BinaryOp::Mod) {
					let ty = left.ty.clone().unwrap(); let name = format!("{}_{}", if *op == BinaryOp::Div { "div" } else { "mod" }, type_tag(ty));
					if !self.helpers.contains(&name) { self.helpers.push(name); }
				}
				self.scan_expr(left); self.scan_expr(right);
			}
			ExprKind::Unary(_, inner) => self.scan_expr(inner),
			ExprKind::Call(_, args) => for arg in args { self.scan_expr(arg); },
			ExprKind::Array(elements) => for element in elements { self.scan_expr(element); },
			ExprKind::Index(array, index) => { self.needs_bounds_check = true; self.scan_expr(array); self.scan_expr(index); },
			ExprKind::StructInit { fields, .. } => { for (_, e) in fields { self.scan_expr(e); } },
			ExprKind::FieldAccess { target, .. } => self.scan_expr(target),
			_ => {}
		}
	}

	pub(crate) fn generate(&mut self, program: &Program) -> String {
		let mut out = String::from("#include <stdbool.h>\n#include <stdint.h>\n#include <inttypes.h>\n#include <stdio.h>\n#include <stdlib.h>\n#include <limits.h>\n#include <string.h>\n\n");
		// usstd：內嵌標頭內容（不依賴 -I），並在連結時帶上對應 .c
		if let Some(root) = stdlib_registry::resolve_stdlib_root() {
			for lib_name in &self.usstds {
				if let Some(lib) = stdlib_registry::find_lib(lib_name) {
					match stdlib_registry::read_header(&root, lib) {
						Ok(header) => {
							let _ = writeln!(out, "/* usstd {lib_name} */");
							out.push_str(&header);
							out.push_str("\n\n");
						}
						Err(err) => {
							let _ = writeln!(out, "/* warning: {err} */");
						}
					}
				}
			}
		} else if !self.usstds.is_empty() {
			for lib_name in &self.usstds {
				if let Some(lib) = stdlib_registry::find_lib(lib_name) {
					let _ = writeln!(out, "#include \"{}\"", lib.header);
				}
			}
			out.push('\n');
		}
		if self.needs_concat { out.push_str(STRING_HELPER); out.push('\n'); }
		if self.needs_bounds_check { out.push_str(ARRAY_BOUNDS_HELPER); out.push('\n'); }
		for helper in &self.helpers { out.push_str(&self.division_helper(helper)); out.push('\n'); }
		// Emit struct typedefs
		for sdef in &self.structs {
			let _ = writeln!(out, "typedef struct {{");
			for (fname, fty) in &sdef.fields {
				let _ = writeln!(out, "    {} {};", fty.c_type(), fname);
			}
			let _ = writeln!(out, "}} {};", sdef.name);
			out.push('\n');
		}
		for function in &program.functions { let _ = writeln!(out, "{};", self.signature(function)); }
		out.push('\n');
		for function in &program.functions { out.push_str(&self.function(function)); out.push('\n'); }
		out
	}

	fn signature(&self, function: &Function) -> String {
		let params = if function.params.is_empty() { "void".into() } else { function.params.iter().map(c_param_decl).collect::<Vec<_>>().join(", ") };
		format!("{} {}({})", function.return_type.c_type(), c_fn(&function.name), params)
	}

	fn function(&mut self, function: &Function) -> String {
		self.mut_borrow_params = function.params.iter()
			.filter(|param| param.mode == ParamMode::MutBorrow)
			.map(|param| param.name.clone())
			.collect();
		self.struct_ptr_params = function.params.iter()
			.filter(|param| matches!(param.ty, Type::Struct(_)) && matches!(param.mode, ParamMode::Borrow | ParamMode::MutBorrow))
			.map(|param| param.name.clone())
			.collect();
		let mut lines = vec![format!("{} {{", self.signature(function))];
		self.block(&function.body, 1, &mut lines);
		self.mut_borrow_params.clear();
		self.struct_ptr_params.clear();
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
						lines.push(format!("{indent}{} = {};", c_decl(ty.clone(), &c_var(name), *mutable), self.expr(value)));
					}
				}
				StmtKind::Assign { name, value } => lines.push(format!("{indent}{} = {};", self.name_ref(name), self.expr(value))),
				StmtKind::AssignIndex { name, index, value } => {
					let length = self.array_lengths.get(name).copied().unwrap_or(0);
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
							lines.push(self.input_stmt(variable_name, args[0].ty.clone().unwrap(), &indent));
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
				StmtKind::AssignField { target, value } => {
					lines.push(format!("{indent}{} = {};", self.expr(target), self.expr(value)));
				}
			}
		}
	}

	fn print_stmt(&self, expr: &Expr, indent: &str) -> String {
		let value = self.expr(expr);
		match expr.ty.clone().unwrap() {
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
			ExprKind::Int(value, ty) => c_int_literal(*value, ty.clone()),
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
				if matches!(op, BinaryOp::Div | BinaryOp::Mod) { return format!("eg_internal_{}_{}({lhs}, {rhs})", if *op == BinaryOp::Div { "div" } else { "mod" }, type_tag(left.ty.clone().unwrap())); }
				if matches!(op, BinaryOp::Eq | BinaryOp::Ne) && left.ty == Some(Type::String) {
					return format!("(strcmp({lhs}, {rhs}) {} 0)", if *op == BinaryOp::Eq { "==" } else { "!=" });
				}
				format!("({lhs} {} {rhs})", c_operator(*op))
			}
			ExprKind::Array(elements) => format!("{{{}}}", elements.iter().map(|element| self.expr(element)).collect::<Vec<_>>().join(", ")),
			ExprKind::Index(array, index) => {
				let ExprKind::Name(name) = &array.kind else { unreachable!("array base is validated before code generation") };
				let length = self.array_lengths.get(name).copied().unwrap_or(0);
				format!("{}[eg_internal_array_index((uintmax_t)({}), {length})]", c_var(name), self.expr(index))
			}
			ExprKind::Call(name, args) => {
				let params = self.signatures.get(name);
				let rendered = args.iter().enumerate().map(|(index, arg)| {
					let value = self.expr(arg);
					if let Some(param) = params.and_then(|items| items.get(index)) {
						if param.mode == ParamMode::MutBorrow {
							// MutBorrow 參數：傳位址。若引數已是 &mu x，取內部變數名。
							match &arg.kind {
								ExprKind::Name(variable) => return format!("&{}", self.name_ref(variable)),
								ExprKind::Unary(UnaryOp::MutBorrow, inner) => {
									if let ExprKind::Name(variable) = &inner.kind {
										return format!("&{}", self.name_ref(variable));
									}
								}
								_ => {}
							}
						}
						if param.mode == ParamMode::Borrow && matches!(param.ty, Type::Struct(_)) {
							if let ExprKind::Name(variable) = &arg.kind { return format!("&{}", self.name_ref(variable)); }
						}
					}
					value
				}).collect::<Vec<_>>().join(", ");
				let callee = self
					.std_c_names
					.get(name)
					.cloned()
					.unwrap_or_else(|| c_fn(name));
				format!("{callee}({rendered})")
			}
			ExprKind::StructInit { name, fields } => {
				let parts = fields.iter().map(|(field, value)| format!(".{} = {}", field, self.expr(value))).collect::<Vec<_>>().join(", ");
				format!("({name}){{ {parts} }}")
			}
			ExprKind::FieldAccess { target, field } => {
				let use_arrow = match &target.kind {
					ExprKind::Name(n) => self.struct_ptr_params.contains(n),
					_ => false,
				};
				let base = self.expr(target);
				if use_arrow {
					format!("{base}->{field}")
				} else {
					format!("{base}.{field}")
				}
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
	match ty { Type::I8 => "i8", Type::I16 => "i16", Type::I32 => "i32", Type::I64 => "i64", Type::Isize => "isize", Type::U8 => "u8", Type::U16 => "u16", Type::U32 => "u32", Type::U64 => "u64", Type::Usize => "usize", Type::F32 => "f32", Type::F64 => "f64", Type::Bool => "bool", Type::Char => "char", Type::String => "string", Type::Void => "void", Type::Struct(_) => "struct" }
}

fn type_from_tag(tag: &str) -> Type { Type::parse(tag).unwrap() }

fn c_fn(name: &str) -> String { if name == "main" { "main".into() } else { format!("eg_fn_{name}") } }
fn c_var(name: &str) -> String { format!("eg_var_{name}") }

fn c_decl(ty: Type, name: &str, mutable: bool) -> String {
	if ty == Type::String { format!("const char *{} {name}", if mutable { "" } else { "const" }) }
	else { format!("{}{} {name}", if mutable { "" } else { "const " }, ty.c_type()) }
}

fn c_param_decl(param: &Param) -> String {
	match param.mode {
		ParamMode::MutBorrow => {
			let pointer_type = if param.ty == Type::String { "const char **".to_string() } else { format!("{} *", param.ty.c_type()) };
			format!("{pointer_type}{}", c_var(&param.name))
		}
		ParamMode::Borrow if matches!(param.ty, Type::Struct(_)) => {
			format!("const {} *{}", param.ty.c_type(), c_var(&param.name))
		}
		ParamMode::Borrow if param.ty == Type::String => {
			format!("const char * const {}", c_var(&param.name))
		}
		_ => c_decl(param.ty.clone(), &c_var(&param.name), param.mutable_binding)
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

pub(crate) fn compile(source: &str) -> Result<String, CompileError> {
	let program = parse_and_check(source)?;
	let mut generator = CGenerator::new(&program);
	Ok(generator.generate(&program))
}

