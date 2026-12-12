//! AST 與語言型別定義：集中列出 parser、checker、codegen 共用的節點。

use crate::token::Token;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Type {
	I8, I16, I32, I64, Isize,
	U8, U16, U32, U64, Usize,
	F32, F64, Bool, Char, String, Void,
	Struct(String),
}

impl Type {
	pub(crate) fn parse(name: &str) -> Option<Self> {
		Some(match name {
			"i8" => Self::I8, "i16" => Self::I16, "i32" => Self::I32, "i64" => Self::I64,
			"isize" => Self::Isize, "u8" => Self::U8, "u16" => Self::U16, "u32" => Self::U32,
			"u64" => Self::U64, "usize" => Self::Usize, "f32" => Self::F32, "f64" => Self::F64,
			"bool" => Self::Bool, "char" => Self::Char, "string" => Self::String, "void" => Self::Void,
			_ => return None,
		})
	}

	pub(crate) fn is_integer(&self) -> bool {
		matches!(self, Self::I8 | Self::I16 | Self::I32 | Self::I64 | Self::Isize | Self::U8 | Self::U16 | Self::U32 | Self::U64 | Self::Usize)
	}

	pub(crate) fn is_signed(&self) -> bool { matches!(self, Self::I8 | Self::I16 | Self::I32 | Self::I64 | Self::Isize) }
	pub(crate) fn is_numeric(&self) -> bool { self.is_integer() || matches!(self, Self::F32 | Self::F64) }
	pub(crate) fn is_float(&self) -> bool { matches!(self, Self::F32 | Self::F64) }
	pub(crate) fn is_copy(&self) -> bool {
		!matches!(self, Self::String | Self::Struct(_))
	}

	pub(crate) fn c_type(&self) -> String {
		match self {
			Self::I8 => "int8_t".into(), Self::I16 => "int16_t".into(), Self::I32 => "int32_t".into(), Self::I64 => "int64_t".into(),
			Self::Isize => "intptr_t".into(), Self::U8 => "uint8_t".into(), Self::U16 => "uint16_t".into(), Self::U32 => "uint32_t".into(),
			Self::U64 => "uint64_t".into(), Self::Usize => "uintptr_t".into(), Self::F32 => "float".into(), Self::F64 => "double".into(),
			Self::Bool => "bool".into(), Self::Char => "char".into(), Self::String => "const char *".into(), Self::Void => "void".into(),
			Self::Struct(name) => name.clone(),
		}
	}

	pub(crate) fn int_limits(&self) -> Option<(i128, u128)> {
		Some(match self {
			Self::I8 => (i8::MIN as i128, i8::MAX as u128), Self::I16 => (i16::MIN as i128, i16::MAX as u128),
			Self::I32 => (i32::MIN as i128, i32::MAX as u128), Self::I64 => (i64::MIN as i128, i64::MAX as u128),
			Self::Isize => (isize::MIN as i128, isize::MAX as u128), Self::U8 => (0, u8::MAX as u128),
			Self::U16 => (0, u16::MAX as u128), Self::U32 => (0, u32::MAX as u128), Self::U64 => (0, u64::MAX as u128),
			Self::Usize => (0, usize::MAX as u128), _ => return None,
		})
	}

	pub(crate) fn display(&self) -> String {
		match self {
			Self::Struct(name) => name.clone(),
			other => format!("{:?}", other).to_lowercase(),
		}
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ParamMode { Borrow, MutBorrow, Take }

impl ParamMode {
	pub(crate) fn mutable_binding(self) -> bool { self == Self::MutBorrow }
}

#[derive(Clone, Debug)]
pub(crate) struct Param {
	pub(crate) name: String,
	pub(crate) ty: Type,
	pub(crate) mode: ParamMode,
	pub(crate) mutable_binding: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct StructDef {
	pub(crate) name: String,
	pub(crate) fields: Vec<(String, Type)>,
	pub(crate) line: usize,
}

#[derive(Clone, Debug)]
pub(crate) struct Function {
	pub(crate) name: String,
	pub(crate) params: Vec<Param>,
	pub(crate) return_type: Type,
	pub(crate) body: Vec<Stmt>,
	pub(crate) line: usize,
}

#[derive(Clone, Debug)]
pub(crate) struct Program {
	/// `usstd io;` 等標準庫引用（順序保留；合法性由 checker 驗證）
	pub(crate) usstds: Vec<String>,
	pub(crate) structs: Vec<StructDef>,
	pub(crate) functions: Vec<Function>,
}

#[derive(Clone, Debug)]
pub(crate) struct Expr {
	pub(crate) kind: ExprKind,
	pub(crate) token: Token,
	pub(crate) ty: Option<Type>,
}

#[derive(Clone, Debug)]
pub(crate) enum ExprKind {
	Int(i128, Type), Float(f64, Type), Bool(bool), Char(u8), String(String), Name(String),
	Unary(UnaryOp, Box<Expr>), Binary(BinaryOp, Box<Expr>, Box<Expr>),
	Call(String, Vec<Expr>), Array(Vec<Expr>), Index(Box<Expr>, Box<Expr>),
	StructInit { name: String, fields: Vec<(String, Expr)> },
	FieldAccess { target: Box<Expr>, field: String },
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum UnaryOp { Neg, Not, MutBorrow }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BinaryOp { Or, And, Eq, Ne, Lt, Le, Gt, Ge, Add, Sub, Mul, Div, Mod }

#[derive(Clone, Debug)]
pub(crate) enum Update { Assign(String, Expr, Token), Value(Expr) }

#[derive(Clone, Debug)]
pub(crate) struct Stmt {
	pub(crate) kind: StmtKind,
	pub(crate) token: Token,
}

#[derive(Clone, Debug)]
pub(crate) enum StmtKind {
	Let { name: String, ty: Type, mutable: bool, array_len: Option<usize>, value: Expr },
	Assign { name: String, value: Expr },
	AssignField { target: Expr, value: Expr },
	AssignIndex { name: String, index: Expr, value: Expr },
	Return(Option<Expr>),
	If { condition: Expr, yes: Vec<Stmt>, no: Vec<Stmt> },
	While { condition: Expr, body: Vec<Stmt>, update: Option<Update>, update_target: Option<String> },
	Call(Expr),
}
