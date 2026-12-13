//! 標準庫註冊表：usstd 名稱 ↔ 標頭 / 原始碼 / EasyGold 可見函式簽名。
//!
//! Release 時 `stdlib/` 與 `easygold` 執行檔放在同一目錄（或子目錄 stdlib/），
//! 執行期以「執行檔所在目錄」為基準尋找，不依賴使用者 cwd。

use crate::ast::{Param, ParamMode, Type};
use std::path::{Path, PathBuf};

/// 一個標準庫提供的 EasyGold 函式簽名（給 checker 用）。
#[derive(Clone, Debug)]
pub(crate) struct StdFn {
	pub(crate) name: &'static str,
	pub(crate) params: &'static [StdParam],
	pub(crate) return_type: Type,
	/// 對應的 C 符號（codegen 呼叫時使用）
	pub(crate) c_name: &'static str,
}

#[derive(Clone, Debug)]
pub(crate) struct StdParam {
	pub(crate) name: &'static str,
	pub(crate) ty: Type,
	pub(crate) mode: ParamMode,
}

#[derive(Clone, Debug)]
pub(crate) struct StdLib {
	pub(crate) name: &'static str,
	/// 相對於 stdlib 根目錄的標頭檔名
	pub(crate) header: &'static str,
	/// 相對於 stdlib 根目錄的 C 原始檔名（連結時交給 gcc）
	pub(crate) source: &'static str,
	pub(crate) functions: &'static [StdFn],
}

const IO_FNS: &[StdFn] = &[
	StdFn {
		name: "println",
		params: &[StdParam { name: "s", ty: Type::String, mode: ParamMode::Borrow }],
		return_type: Type::Void,
		c_name: "eg_println",
	},
	StdFn {
		name: "print_str",
		params: &[StdParam { name: "s", ty: Type::String, mode: ParamMode::Borrow }],
		return_type: Type::Void,
		c_name: "eg_print_str",
	},
	StdFn {
		name: "read_line",
		params: &[StdParam { name: "out", ty: Type::String, mode: ParamMode::MutBorrow }],
		return_type: Type::I32,
		c_name: "eg_read_line",
	},
	StdFn {
		name: "read_i32",
		params: &[StdParam { name: "out", ty: Type::I32, mode: ParamMode::MutBorrow }],
		return_type: Type::I32,
		c_name: "eg_read_i32",
	},
	StdFn {
		name: "read_i64",
		params: &[StdParam { name: "out", ty: Type::I64, mode: ParamMode::MutBorrow }],
		return_type: Type::I32,
		c_name: "eg_read_i64",
	},
	StdFn {
		name: "read_f64",
		params: &[StdParam { name: "out", ty: Type::F64, mode: ParamMode::MutBorrow }],
		return_type: Type::I32,
		c_name: "eg_read_f64",
	},
];

const FS_FNS: &[StdFn] = &[
	StdFn {
		name: "read_file",
		params: &[
			StdParam { name: "path", ty: Type::String, mode: ParamMode::Borrow },
			StdParam { name: "contents", ty: Type::String, mode: ParamMode::MutBorrow },
		],
		return_type: Type::I32,
		c_name: "eg_fs_read_text",
	},
	StdFn {
		name: "write_file",
		params: &[
			StdParam { name: "path", ty: Type::String, mode: ParamMode::Borrow },
			StdParam { name: "contents", ty: Type::String, mode: ParamMode::Borrow },
		],
		return_type: Type::I32,
		c_name: "eg_fs_write_text",
	},
	StdFn {
		name: "path_type",
		params: &[StdParam { name: "path", ty: Type::String, mode: ParamMode::Borrow }],
		return_type: Type::I32,
		c_name: "eg_fs_file_or_dir_type",
	},
	StdFn {
		name: "create_directory",
		params: &[StdParam { name: "path", ty: Type::String, mode: ParamMode::Borrow }],
		return_type: Type::I32,
		c_name: "eg_fs_create_directory",
	},
	StdFn {
		name: "is_file",
		params: &[StdParam { name: "path", ty: Type::String, mode: ParamMode::Borrow }],
		return_type: Type::Bool,
		c_name: "eg_fs_is_file",
	},
	StdFn {
		name: "is_directory",
		params: &[StdParam { name: "path", ty: Type::String, mode: ParamMode::Borrow }],
		return_type: Type::Bool,
		c_name: "eg_fs_is_directory",
	},
	StdFn {
		name: "free_file_contents",
		params: &[StdParam { name: "contents", ty: Type::String, mode: ParamMode::Take }],
		return_type: Type::Void,
		c_name: "eg_fs_free_file_contents",
	},
];

pub(crate) static LIBS: &[StdLib] = &[
	StdLib {
		name: "io",
		header: "io.h",
		source: "io.c",
		functions: IO_FNS,
	},
	StdLib {
		name: "fs",
		header: "fs.h",
		source: "fs.c",
		functions: FS_FNS,
	},
];

pub(crate) fn find_lib(name: &str) -> Option<&'static StdLib> {
	LIBS.iter().find(|lib| lib.name == name)
}

pub(crate) fn all_lib_names() -> Vec<&'static str> {
	LIBS.iter().map(|lib| lib.name).collect()
}

/// 將 StdFn 轉成 checker 使用的 Param 列表。
pub(crate) fn std_fn_params(f: &StdFn) -> Vec<Param> {
	f.params
		.iter()
		.map(|p| Param {
			name: p.name.to_string(),
			ty: p.ty.clone(),
			mode: p.mode,
			mutable_binding: p.mode == ParamMode::MutBorrow,
		})
		.collect()
}

/// 尋找 stdlib 根目錄（內含 io.h / io.c）。
/// 優先順序：
/// 1. 環境變數 EASYGOLD_STDLIB
/// 2. `<exe_dir>/stdlib`
/// 3. `<exe_dir>/../stdlib`（cargo run 時 target/debug/../stdlib）
/// 4. 目前工作目錄下的 `stdlib`
pub(crate) fn resolve_stdlib_root() -> Option<PathBuf> {
	if let Ok(p) = std::env::var("EASYGOLD_STDLIB") {
		let path = PathBuf::from(p);
		if path.is_dir() {
			return Some(path);
		}
	}
	if let Ok(exe) = std::env::current_exe() {
		if let Some(dir) = exe.parent() {
			let candidate = dir.join("stdlib");
			if candidate.is_dir() {
				return Some(candidate);
			}
			// cargo run: target/debug/easygold → ../../stdlib from crate root is better as ../stdlib from target
			if let Some(parent) = dir.parent() {
				let candidate = parent.join("stdlib");
				if candidate.is_dir() {
					return Some(candidate);
				}
				if let Some(grand) = parent.parent() {
					let candidate = grand.join("stdlib");
					if candidate.is_dir() {
						return Some(candidate);
					}
				}
			}
		}
	}
	let cwd = PathBuf::from("stdlib");
	if cwd.is_dir() {
		return Some(cwd);
	}
	None
}

pub(crate) fn lib_source_path(root: &Path, lib: &StdLib) -> PathBuf {
	root.join(lib.source)
}

pub(crate) fn lib_header_path(root: &Path, lib: &StdLib) -> PathBuf {
	root.join(lib.header)
}

/// 讀取標頭全文，供 codegen 內嵌（避免依賴 -I 路徑）。
pub(crate) fn read_header(root: &Path, lib: &StdLib) -> Result<String, String> {
	let path = lib_header_path(root, lib);
	std::fs::read_to_string(&path).map_err(|e| format!("cannot read {}: {e}", path.display()))
}
