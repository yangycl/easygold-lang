import argparse
import ast
import re
import shutil
import subprocess
import sys
from dataclasses import dataclass
from pathlib import Path


INTEGER_TYPES = {f"{sign}{bits}" for sign in ("i", "u") for bits in (8, 16, 32, 64)} | {"isize", "usize"}
FLOAT_TYPES = {"f32", "f64"}
NUMERIC_TYPES = INTEGER_TYPES | FLOAT_TYPES
TYPES = NUMERIC_TYPES | {"bool", "char", "string", "void"}
C_TYPES = {
	**{f"i{bits}": f"int{bits}_t" for bits in (8, 16, 32, 64)},
	**{f"u{bits}": f"uint{bits}_t" for bits in (8, 16, 32, 64)},
	"isize": "intptr_t",
	"usize": "uintptr_t",
	"f32": "float",
	"f64": "double",
	"bool": "bool",
	"char": "char",
	"string": "const char *",
	"void": "void",
}
INTEGER_LIMITS = {
	**{f"i{bits}": (-(2 ** (bits - 1)), 2 ** (bits - 1) - 1) for bits in (8, 16, 32, 64)},
	**{f"u{bits}": (0, 2**bits - 1) for bits in (8, 16, 32, 64)},
	"isize": (-sys.maxsize - 1, sys.maxsize),
	"usize": (0, 2 * sys.maxsize + 1),
}
OPERATORS: dict[str, tuple[int, str]] = {
	"||": (1, "or"),
	"&&": (2, "and"),
	"==": (3, "eq"),
	"!=": (3, "ne"),
	"<": (4, "lt"),
	"<=": (4, "le"),
	">": (4, "gt"),
	">=": (4, "ge"),
	"+": (5, "add"),
	"-": (5, "sub"),
	"*": (6, "mul"),
	"/": (6, "div"),
	"%": (6, "mod"),
}
TOKEN_PATTERN = re.compile(
	r"(?P<SPACE>\s+)|(?P<LINE_COMMENT>//[^\n]*)|(?P<BLOCK_COMMENT>/\*[\s\S]*?\*/)|"
	r"(?P<STRING>\"(?:\\.|[^\"\\\n])*\")|(?P<CHAR>'(?:\\.|[^'\\\n])')|"
	r"(?P<NUMBER>\d+(?:\.\d+(?:[eE][+-]?\d+)?(?:f32|f64)?|(?:isize|usize|i8|i16|i32|i64|u8|u16|u32|u64|[uU]))?)|(?P<IDENT>[A-Za-z_]\w*)|"
	r"(?P<OP>->|==|!=|<=|>=|&&|\|\||[{}(),;:+\-*/%<>=!])"
)


class CompileError(Exception):
	"""A source-language error with a useful location."""


@dataclass(frozen=True)
class Token:
	value: str
	line: int
	column: int


@dataclass
class Function:
	name: str
	parameters: list[tuple[str, str, bool]]
	return_type: str
	body: list[ast.stmt]
	line: int


def tokenize(source: str) -> list[Token]:
	tokens: list[Token] = []
	position = 0
	while position < len(source):
		match = TOKEN_PATTERN.match(source, position)
		if match is None:
			line = source.count("\n", 0, position) + 1
			column = position - source.rfind("\n", 0, position)
			raise CompileError(f"{line}:{column}: unexpected character {source[position]!r}")
		value = match.group(0)
		if match.lastgroup not in {"SPACE", "LINE_COMMENT", "BLOCK_COMMENT"}:
			line = source.count("\n", 0, position) + 1
			column = position - source.rfind("\n", 0, position)
			tokens.append(Token(value, line, column))
		position = match.end()
	tokens.append(Token("<eof>", source.count("\n") + 1, 1))
	return tokens


class Parser:
	def __init__(self, source: str) -> None:
		self.tokens = tokenize(source)
		self.index = 0
		self.function_arities = self.collect_function_arities()

	def collect_function_arities(self) -> dict[str, int]:
		"""Pre-scan signatures so whitespace-style calls can consume the right number of args."""
		arities: dict[str, int] = {"print": 1}
		index = 0
		while index + 2 < len(self.tokens):
			if self.tokens[index].value != "fn":
				index += 1
				continue
			name_token = self.tokens[index + 1]
			if not re.fullmatch(r"[A-Za-z_]\w*", name_token.value):
				index += 1
				continue
			cursor = index + 2
			parenthesized = self.tokens[cursor].value == "("
			if parenthesized:
				cursor += 1
			arity = 0
			while cursor < len(self.tokens) and self.tokens[cursor].value not in {"->", "<eof>"}:
				if parenthesized and self.tokens[cursor].value == ")":
					break
				if self.tokens[cursor].value == "mut":
					cursor += 1
				if cursor >= len(self.tokens) or not re.fullmatch(r"[A-Za-z_]\w*", self.tokens[cursor].value):
					break
				cursor += 1  # parameter name
				if cursor < len(self.tokens) and self.tokens[cursor].value == ":":
					cursor += 1
				if cursor < len(self.tokens):
					type_name = self.tokens[cursor].value
					if type_name.endswith("mu"):
						type_name = type_name[:-2]
					if type_name not in TYPES:
						break
					arity += 1
					cursor += 1
				if cursor < len(self.tokens) and self.tokens[cursor].value == ",":
					cursor += 1
			arities[name_token.value] = arity
			index = cursor + 1
		return arities

	@property
	def current(self) -> Token:
		return self.tokens[self.index]

	def peek(self, offset: int = 1) -> Token:
		return self.tokens[min(self.index + offset, len(self.tokens) - 1)]

	def take(self) -> Token:
		token = self.current
		self.index += 1
		return token

	def accept(self, value: str) -> Token | None:
		if self.current.value == value:
			return self.take()
		return None

	def expect(self, value: str) -> Token:
		if self.current.value != value:
			self.fail(f"expected {value!r}, found {self.current.value!r}")
		return self.take()

	def expect_identifier(self) -> Token:
		token = self.current
		if not re.fullmatch(r"[A-Za-z_]\w*", token.value) or token.value == "<eof>":
			self.fail("expected an identifier")
		return self.take()

	def fail(self, message: str) -> None:
		raise CompileError(f"{self.current.line}:{self.current.column}: {message}")

	def location(self, node: ast.AST, token: Token) -> ast.AST:
		node.lineno = token.line
		node.col_offset = token.column - 1
		return node

	def parse(self) -> list[Function]:
		functions: list[Function] = []
		while self.current.value != "<eof>":
			functions.append(self.parse_function())
		if not functions:
			self.fail("expected at least one function")
		return functions

	def parse_type(self) -> str:
		token = self.expect_identifier()
		if token.value not in TYPES:
			raise CompileError(f"{token.line}:{token.column}: unknown type {token.value!r}")
		return token.value

	def parse_function(self) -> Function:
		start = self.expect("fn")
		name_token = self.expect_identifier()
		name = name_token.value
		parameters: list[tuple[str, str, bool]] = []
		parenthesized = self.accept("(") is not None
		while True:
			# Parameters end at `->`, or at `)` in the legacy parenthesized form.
			if self.current.value == "->" or (parenthesized and self.current.value == ")"):
				break
			mutable = self.accept("mut") is not None
			parameter = self.expect_identifier()
			self.accept(":")  # Keep accepting the former `name: type` spelling.
			type_token = self.expect_identifier()
			type_name = type_token.value
			if type_name.endswith("mu") and type_name[:-2] in TYPES:
				mutable = True
				type_name = type_name[:-2]
			if type_name not in TYPES:
				raise CompileError(f"{type_token.line}:{type_token.column}: unknown type {type_name!r}")
			if type_name == "void":
				raise CompileError(f"{parameter.line}:{parameter.column}: parameters cannot have type void")
			parameters.append((parameter.value, type_name, mutable))
			if self.accept(",") is None and parenthesized and self.current.value != ")":
				self.fail("expected ',' or ')' after parameter")
		if parenthesized:
			self.expect(")")
		self.expect("->")
		return_type = self.parse_type()
		body = self.parse_block()
		return Function(name, parameters, return_type, body, start.line)

	def parse_block(self) -> list[ast.stmt]:
		self.expect("{")
		statements: list[ast.stmt] = []
		while self.current.value not in {"}", "<eof>"}:
			statements.append(self.parse_statement())
		self.expect("}")
		return statements

	def parse_statement(self) -> ast.stmt:
		start = self.current
		if re.fullmatch(r"[A-Za-z_]\w*", self.current.value):
			type_token = self.peek()
			type_name = type_token.value
			mutable = type_name.endswith("mu") and type_name[:-2] in TYPES
			value_type = type_name[:-2] if mutable else type_name
			if value_type in TYPES and self.peek(2).value == "=":
				name = self.expect_identifier()
				self.take()
				if value_type == "void":
					raise CompileError(f"{name.line}:{name.column}: variables cannot have type void")
				self.expect("=")
				value = self.parse_expression()
				self.expect(";")
				statement = ast.AnnAssign(
					target=ast.Name(id=name.value, ctx=ast.Store()),
					annotation=ast.Name(id=value_type, ctx=ast.Load()),
					value=value,
					simple=1,
				)
				statement._eg_mutable = mutable
				return self.location(statement, start)  # type: ignore[return-value]
		if self.accept("return") is not None:
			value = None if self.current.value == ";" else self.parse_expression()
			self.expect(";")
			return self.location(ast.Return(value=value), start)  # type: ignore[return-value]
		if self.accept("if") is not None:
			test = self.parse_condition()
			body = self.parse_block()
			otherwise: list[ast.stmt] = []
			if self.accept("else") is not None:
				if self.current.value == "if":
					otherwise = [self.parse_statement()]
				else:
					otherwise = self.parse_block()
			return self.location(ast.If(test=test, body=body, orelse=otherwise), start)  # type: ignore[return-value]
		if self.accept("for") is not None:
			test = self.parse_expression()
			self.expect(";")
			if re.fullmatch(r"[A-Za-z_]\w*", self.current.value) and self.peek().value == "=":
				target_token = self.take()
				self.take()
				update: ast.expr | ast.stmt = ast.Assign(
					targets=[ast.Name(id=target_token.value, ctx=ast.Store())],
					value=self.parse_expression(),
				)
				self.location(update, target_token)
			else:
				update = self.parse_expression()
			body = self.parse_block()
			loop = self.location(ast.While(test=test, body=body, orelse=[]), start)
			loop._eg_for_update = update
			return loop  # type: ignore[return-value]
		if self.accept("while") is not None:
			test = self.parse_condition()
			body = self.parse_block()
			return self.location(ast.While(test=test, body=body, orelse=[]), start)  # type: ignore[return-value]
		if self.current.value == "print":
			call = self.parse_expression()
			self.expect(";")
			return self.location(ast.Expr(value=call), start)  # type: ignore[return-value]
		if re.fullmatch(r"[A-Za-z_]\w*", self.current.value) and self.peek().value == "=":
			target = ast.Name(id=self.take().value, ctx=ast.Store())
			self.take()
			value = self.parse_expression()
			self.expect(";")
			return self.location(ast.Assign(targets=[target], value=value), start)  # type: ignore[return-value]
		expression = self.parse_expression()
		self.expect(";")
		if isinstance(expression, ast.Name):
			expression = ast.Call(func=expression, args=[], keywords=[])
		if not isinstance(expression, ast.Call):
			self.fail("only function calls can be used as standalone expressions")
		return self.location(ast.Expr(value=expression), start)  # type: ignore[return-value]

	def parse_condition(self) -> ast.expr:
		if self.accept("(") is not None:
			expression = self.parse_expression()
			self.expect(")")
			return expression
		return self.parse_expression()

	def parse_expression(self, minimum_precedence: int = 1) -> ast.expr:
		left = self.parse_prefix()
		while self.current.value in OPERATORS:
			precedence, operator = OPERATORS[self.current.value]
			if precedence < minimum_precedence:
				break
			token = self.take()
			right = self.parse_expression(precedence + 1)
			if operator in {"or", "and"}:
				op = ast.Or() if operator == "or" else ast.And()
				left = self.location(ast.BoolOp(op=op, values=[left, right]), token)  # type: ignore[assignment]
			elif operator in {"eq", "ne", "lt", "le", "gt", "ge"}:
				if isinstance(left, ast.Compare):
					self.fail("chained comparisons are not supported; join conditions with &&")
				op = {"eq": ast.Eq, "ne": ast.NotEq, "lt": ast.Lt, "le": ast.LtE, "gt": ast.Gt, "ge": ast.GtE}[operator]()
				left = self.location(ast.Compare(left=left, ops=[op], comparators=[right]), token)  # type: ignore[assignment]
			else:
				op = {"add": ast.Add, "sub": ast.Sub, "mul": ast.Mult, "div": ast.Div, "mod": ast.Mod}[operator]()
				left = self.location(ast.BinOp(left=left, op=op, right=right), token)  # type: ignore[assignment]
		return left

	def parse_prefix(self) -> ast.expr:
		token = self.current
		if token.value in {"!", "-"}:
			self.take()
			operand = self.parse_expression(7)
			op = ast.Not() if token.value == "!" else ast.USub()
			return self.location(ast.UnaryOp(op=op, operand=operand), token)  # type: ignore[return-value]
		if token.value == "(":
			self.take()
			expression = self.parse_expression()
			self.expect(")")
			return expression
		if token.value in {"true", "false"}:
			self.take()
			return self.location(ast.Constant(value=token.value == "true"), token)  # type: ignore[return-value]
		if token.value.startswith('"'):
			self.take()
			try:
				string_value = ast.literal_eval(token.value)
			except (SyntaxError, ValueError) as error:
				raise CompileError(f"{token.line}:{token.column}: invalid string literal: {error}") from error
			if "\0" in string_value:
				raise CompileError(f"{token.line}:{token.column}: string literals cannot contain NUL")
			expression = self.location(ast.Constant(value=string_value), token)
			expression._eg_type = "string"
			return expression  # type: ignore[return-value]
		if token.value.startswith("'"):
			self.take()
			try:
				char_value = ast.literal_eval(token.value)
			except (SyntaxError, ValueError) as error:
				raise CompileError(f"{token.line}:{token.column}: invalid character literal: {error}") from error
			if len(char_value) != 1 or ord(char_value) > 127:
				raise CompileError(f"{token.line}:{token.column}: char literals must be one ASCII character")
			expression = self.location(ast.Constant(value=ord(char_value)), token)
			expression._eg_type = "char"
			return expression  # type: ignore[return-value]
		if re.fullmatch(r"\d+(?:\.\d+(?:[eE][+-]?\d+)?(?:f32|f64)?|(?:isize|usize|i8|i16|i32|i64|u8|u16|u32|u64|[uU]))?", token.value):
			self.take()
			suffix_match = re.search(r"(?:isize|usize|i8|i16|i32|i64|u8|u16|u32|u64|f32|f64|[uU])$", token.value)
			suffix = suffix_match.group(0) if suffix_match else None
			number_text = token.value[:-len(suffix)] if suffix else token.value
			number: int | float = float(number_text) if "." in number_text else int(number_text)
			expression = self.location(ast.Constant(value=number), token)
			literal_type = "u32" if suffix in {"u", "U"} else suffix
			expression._eg_type = literal_type or ("f64" if isinstance(number, float) else "i32")
			return expression  # type: ignore[return-value]
		if re.fullmatch(r"[A-Za-z_]\w*", token.value) and token.value != "<eof>":
			self.take()
			name = ast.Name(id=token.value, ctx=ast.Load())
			if self.accept("(") is not None:
				arguments: list[ast.expr] = []
				if self.current.value != ")":
					while True:
						arguments.append(self.parse_expression())
						if self.accept(",") is None:
							break
				self.expect(")")
				return self.location(ast.Call(func=name, args=arguments, keywords=[]), token)  # type: ignore[return-value]
			if token.value in self.function_arities and self.starts_expression(self.current):
				arguments = []
				for argument_index in range(self.function_arities[token.value]):
					arguments.append(self.parse_expression())
					if argument_index + 1 < self.function_arities[token.value]:
						self.accept(",")
				return self.location(ast.Call(func=name, args=arguments, keywords=[]), token)  # type: ignore[return-value]
			return self.location(name, token)  # type: ignore[return-value]
		self.fail(f"expected an expression, found {token.value!r}")

	@staticmethod
	def starts_expression(token: Token) -> bool:
		return (
		token.value in {"(", "!", "-", "true", "false"}
		or token.value.startswith(('"', "'"))
		or re.fullmatch(r"\d+(?:\.\d+.*)?", token.value) is not None
		or (re.fullmatch(r"[A-Za-z_]\w*", token.value) is not None and token.value not in {"else", "return", "if", "while"})
		)


def constant_number(expression: ast.expr) -> int | float | None:
	"""Evaluate simple numeric constants for compile-time safety checks."""
	if isinstance(expression, ast.Constant) and isinstance(expression.value, (int, float)) and not isinstance(expression.value, bool):
		return expression.value
	if isinstance(expression, ast.UnaryOp) and isinstance(expression.op, ast.USub):
		value = constant_number(expression.operand)
		return None if value is None else -value
	if isinstance(expression, ast.BinOp):
		left = constant_number(expression.left)
		right = constant_number(expression.right)
		if left is None or right is None:
			return None
		if isinstance(expression.op, ast.Add):
			return left + right
		if isinstance(expression.op, ast.Sub):
			return left - right
		if isinstance(expression.op, ast.Mult):
			return left * right
		if isinstance(expression.op, (ast.Div, ast.Mod)) and right != 0:
			quotient = abs(left) // abs(right)
			if (left < 0) != (right < 0):
				quotient = -quotient
			return quotient if isinstance(expression.op, ast.Div) else left - quotient * right
	return None


class TypeChecker:
	def __init__(self, functions: list[Function]) -> None:
		self.functions = {function.name: function for function in functions}
		self.signatures = {
			function.name: ([parameter[1] for parameter in function.parameters], function.return_type)
			for function in functions
		}
		self.expression_types: dict[int, str] = {}
		self.scopes: list[dict[str, tuple[str, bool]]] = []
		self.return_type = "void"

	@staticmethod
	def fail(node: ast.AST, message: str) -> None:
		line = getattr(node, "lineno", 1)
		column = getattr(node, "col_offset", 0) + 1
		raise CompileError(f"{line}:{column}: {message}")

	def lookup(self, name: str, node: ast.AST) -> tuple[str, bool]:
		for scope in reversed(self.scopes):
			if name in scope:
				return scope[name]
		self.fail(node, f"unknown variable {name!r}")
		raise AssertionError("unreachable")

	def check(self) -> None:
		if "main" not in self.functions:
			raise CompileError("missing entry point: add `fn main() -> i32 { ... }`")
		main = self.functions["main"]
		if main.parameters or main.return_type != "i32":
			raise CompileError("main must have signature `fn main() -> i32`")
		for function in self.functions.values():
			if function.name == "print":
				raise CompileError("function name 'print' is reserved")
			self.check_function(function)

	def check_function(self, function: Function) -> None:
		self.return_type = function.return_type
		self.scopes = [{}]
		for name, value_type, mutable in function.parameters:
			if name in self.scopes[0]:
				raise CompileError(f"{function.line}: duplicate parameter {name!r}")
			self.scopes[0][name] = (value_type, mutable)
		returns = self.check_block(function.body, create_scope=False)
		if function.return_type != "void" and not returns:
			raise CompileError(f"{function.line}: function {function.name!r} may finish without returning {function.return_type}")

	def check_block(self, statements: list[ast.stmt], create_scope: bool = True) -> bool:
		if create_scope:
			self.scopes.append({})
		definitely_returns = False
		for statement in statements:
			if definitely_returns:
				self.fail(statement, "unreachable statement")
			returns = self.check_statement(statement)
			definitely_returns = returns
		if create_scope:
			self.scopes.pop()
		return definitely_returns

	def check_statement(self, statement: ast.stmt) -> bool:
		if isinstance(statement, ast.AnnAssign):
			assert isinstance(statement.target, ast.Name) and isinstance(statement.annotation, ast.Name)
			name = statement.target.id
			if any(name in scope for scope in self.scopes):
				self.fail(statement, f"variable {name!r} is already declared; shadowing is not supported")
			expected = statement.annotation.id
			actual = self.check_expression(statement.value)
			if actual != expected:
				self.fail(statement, f"cannot initialize {expected} variable {name!r} with {actual}")
			self.scopes[-1][name] = (expected, bool(getattr(statement, "_eg_mutable", False)))
			return False
		if isinstance(statement, ast.Assign):
			target = statement.targets[0]
			assert isinstance(target, ast.Name)
			target_type, mutable = self.lookup(target.id, statement)
			if not mutable:
				self.fail(statement, f"cannot assign to immutable variable {target.id!r}; declare it with a `mu` type suffix")
			actual = self.check_expression(statement.value)
			if actual != target_type:
				self.fail(statement, f"cannot assign {actual} to {target_type} variable {target.id!r}")
			return False
		if isinstance(statement, ast.Return):
			if statement.value is None:
				if self.return_type != "void":
					self.fail(statement, f"expected a {self.return_type} return value")
			else:
				actual = self.check_expression(statement.value)
				if self.return_type == "void":
					self.fail(statement, "void functions cannot return a value")
				if actual != self.return_type:
					self.fail(statement, f"expected return type {self.return_type}, found {actual}")
			return True
		if isinstance(statement, ast.If):
			if self.check_expression(statement.test) != "bool":
				self.fail(statement.test, "if condition must have type bool")
			body_returns = self.check_block(statement.body)
			else_returns = self.check_block(statement.orelse) if statement.orelse else False
			return body_returns and else_returns
		if isinstance(statement, ast.While):
			if self.check_expression(statement.test) != "bool":
				self.fail(statement.test, "while condition must have type bool")
			update = getattr(statement, "_eg_for_update", None)
			if update is not None:
				if not isinstance(statement.test, ast.Compare) or not isinstance(statement.test.left, ast.Name):
					self.fail(statement, "for condition must compare a control variable, such as `i < 50`")
				control_name = statement.test.left.id
				control_type, control_mutable = self.lookup(control_name, statement)
				if not control_mutable or control_type not in NUMERIC_TYPES:
					self.fail(statement, "for loop control variable must be a mutable numeric variable")
				if isinstance(update, ast.Assign):
					target = update.targets[0]
					assert isinstance(target, ast.Name)
					if target.id != control_name:
						self.fail(update, f"for update must assign to control variable {control_name!r}")
					self.check_statement(update)
				else:
					update_type = self.check_expression(update)
					if update_type != control_type:
						self.fail(update, f"for update must produce {control_type}, found {update_type}")
				statement._eg_update_target = control_name
			self.check_block(statement.body)
			return False
		if isinstance(statement, ast.Expr) and isinstance(statement.value, ast.Call):
			call = statement.value
			if isinstance(call.func, ast.Name) and call.func.id == "print":
				if len(call.args) != 1:
					self.fail(call, "print expects exactly one argument")
				argument_type = self.check_expression(call.args[0])
				if argument_type not in NUMERIC_TYPES | {"bool"}:
					if argument_type not in {"char", "string"}:
						self.fail(call, "print supports integer, floating-point, bool, char, or string values")
				return False
			self.check_expression(call, allow_void=True)
			return False
		self.fail(statement, "unsupported statement")
		return False

	def check_expression(self, expression: ast.expr, allow_void: bool = False) -> str:
		result: str
		if isinstance(expression, ast.Constant):
			if isinstance(expression.value, bool):
				result = "bool"
			elif isinstance(expression.value, int):
				result = getattr(expression, "_eg_type", "i32")
				if result == "char":
					minimum, maximum = 0, 127
				else:
					minimum, maximum = INTEGER_LIMITS[result]
				if not minimum <= expression.value <= maximum:
					self.fail(expression, f"integer literal is outside the range of {result}")
			elif isinstance(expression.value, float):
				result = getattr(expression, "_eg_type", "f64")
				if result == "f32" and abs(expression.value) > 3.402823466e38:
					self.fail(expression, "floating-point literal is outside the range of f32")
			elif isinstance(expression.value, str):
				result = getattr(expression, "_eg_type", "string")
			else:
				self.fail(expression, "unsupported literal")
				raise AssertionError("unreachable")
		elif isinstance(expression, ast.Name):
			result = self.lookup(expression.id, expression)[0]
		elif isinstance(expression, ast.UnaryOp):
			if isinstance(expression.op, ast.Not):
				operand_type = self.check_expression(expression.operand)
				if operand_type != "bool":
					self.fail(expression, "operator ! requires a bool")
				result = "bool"
			else:
				if (
					isinstance(expression.operand, ast.Constant)
					and isinstance(expression.operand.value, int)
					and not isinstance(expression.operand.value, bool)
				):
					operand_type = getattr(expression.operand, "_eg_type", "i32")
					negative_value = -expression.operand.value
					minimum, maximum = INTEGER_LIMITS.get(operand_type, (0, -1))
					if operand_type in INTEGER_TYPES and minimum <= negative_value <= maximum:
						self.expression_types[id(expression.operand)] = operand_type
						result = operand_type
						self.expression_types[id(expression)] = result
						return result
					self.fail(expression, f"negative integer literal is outside the range of {operand_type}")
				operand_type = self.check_expression(expression.operand)
				if operand_type not in {"i8", "i16", "i32", "i64", "isize", "f32", "f64"}:
					self.fail(expression, "unary - requires a signed integer or float")
				result = operand_type
		elif isinstance(expression, ast.BinOp):
			left = self.check_expression(expression.left)
			right = self.check_expression(expression.right)
			if left == right == "string" and isinstance(expression.op, ast.Add):
				result = "string"
				self.expression_types[id(expression)] = result
				return result
			if left != right or left not in NUMERIC_TYPES:
				self.fail(expression, "arithmetic operands must have the same numeric type; strings only support concatenation with +")
			if isinstance(expression.op, ast.Mod) and left in FLOAT_TYPES:
				self.fail(expression, "remainder is only supported for integer types")
			if isinstance(expression.op, (ast.Div, ast.Mod)):
				constant_value = constant_number(expression.right)
				if constant_value == 0:
					self.fail(expression.right, "division or remainder by zero")
			result = left
		elif isinstance(expression, ast.BoolOp):
			if any(self.check_expression(value) != "bool" for value in expression.values):
				self.fail(expression, "logical operators && and || require bool operands")
			result = "bool"
		elif isinstance(expression, ast.Compare):
			left = self.check_expression(expression.left)
			right = self.check_expression(expression.comparators[0])
			if left != right or left not in NUMERIC_TYPES | {"bool", "char", "string"}:
				self.fail(expression, "comparison operands must have the same supported scalar type")
			if left == "bool" and not isinstance(expression.ops[0], (ast.Eq, ast.NotEq)):
				self.fail(expression, "bool values only support == and !=")
			if left == "string" and not isinstance(expression.ops[0], (ast.Eq, ast.NotEq)):
				self.fail(expression, "strings only support == and !=")
			result = "bool"
		elif isinstance(expression, ast.Call):
			if not isinstance(expression.func, ast.Name):
				self.fail(expression, "only direct function calls are supported")
			name = expression.func.id
			signature = self.signatures.get(name)
			if signature is None:
				self.fail(expression, f"unknown function {name!r}")
			parameter_types, return_type = signature
			if len(expression.args) != len(parameter_types):
				self.fail(expression, f"function {name!r} expects {len(parameter_types)} argument(s)")
			for argument, expected in zip(expression.args, parameter_types):
				actual = self.check_expression(argument)
				if actual != expected:
					self.fail(argument, f"argument to {name!r} must be {expected}, found {actual}")
			if return_type == "void" and not allow_void:
				self.fail(expression, f"void function {name!r} cannot be used as a value")
			result = return_type
		else:
			self.fail(expression, "unsupported expression")
			raise AssertionError("unreachable")
		self.expression_types[id(expression)] = result
		return result


class CGenerator:
	def __init__(self, functions: list[Function], checker: TypeChecker) -> None:
		self.functions = functions
		self.checker = checker

	@staticmethod
	def c_function(name: str) -> str:
		return "main" if name == "main" else f"eg_fn_{name}"

	@staticmethod
	def c_variable(name: str) -> str:
		return f"eg_var_{name}"

	def c_parameter(self, parameter: tuple[str, str, bool]) -> str:
		name, value_type, mutable = parameter
		return self.c_declaration(value_type, self.c_variable(name), mutable)

	@staticmethod
	def c_declaration(value_type: str, name: str, mutable: bool) -> str:
		if value_type == "string":
			pointer_const = "" if mutable else "const"
			return f"const char *{pointer_const} {name}"
		const = "" if mutable else "const "
		return f"{const}{C_TYPES[value_type]} {name}"

	def generate(self) -> str:
		output = [
			"#include <stdbool.h>",
			"#include <stdint.h>",
			"#include <inttypes.h>",
			"#include <stdio.h>",
			"#include <stdlib.h>",
			"#include <limits.h>",
			"#include <string.h>",
		]
		needed_helpers: set[str] = set()
		needs_string_concat = False
		for function in self.functions:
			for node in ast.walk(ast.Module(body=function.body, type_ignores=[])):
				if isinstance(node, ast.BinOp):
					if isinstance(node.op, (ast.Div, ast.Mod)):
						operation = "div" if isinstance(node.op, ast.Div) else "mod"
						operand_type = self.checker.expression_types[id(node.left)]
						needed_helpers.add(f"{operation}_{operand_type}")
					elif isinstance(node.op, ast.Add) and self.checker.expression_types[id(node)] == "string":
						needs_string_concat = True
		if needs_string_concat:
			output.extend([
				"",
				"typedef struct eg_string_node {",
				"    char *value;",
				"    struct eg_string_node *next;",
				"} eg_string_node;",
				"static eg_string_node *eg_allocated_strings = NULL;",
				"static bool eg_string_cleanup_registered = false;",
				"static void eg_internal_free_strings(void) {",
				"    eg_string_node *node = eg_allocated_strings;",
				"    while (node != NULL) {",
				"        eg_string_node *next = node->next;",
				"        free(node->value);",
				"        free(node);",
				"        node = next;",
				"    }",
				"}",
			"static const char *eg_internal_string_concat(const char *left, const char *right) {",
			'    if (!eg_string_cleanup_registered) {',
			'        if (atexit(eg_internal_free_strings) != 0) { fputs("could not register string cleanup\\n", stderr); exit(1); }',
			"        eg_string_cleanup_registered = true;",
			"    }",
			"    size_t left_length = strlen(left);",
			"    size_t right_length = strlen(right);",
			"    if (right_length == SIZE_MAX || left_length > SIZE_MAX - right_length - 1) {",
			'        fputs("string concatenation is too large\\n", stderr); exit(1);',
			"    }",
			"    char *result = malloc(left_length + right_length + 1);",
			'    if (result == NULL) { fputs("out of memory while concatenating strings\\n", stderr); exit(1); }',
			"    memcpy(result, left, left_length);",
			"    memcpy(result + left_length, right, right_length + 1);",
			"    eg_string_node *node = malloc(sizeof *node);",
			'    if (node == NULL) { free(result); fputs("out of memory while tracking strings\\n", stderr); exit(1); }',
			"    node->value = result;",
			"    node->next = eg_allocated_strings;",
			"    eg_allocated_strings = node;",
			"    return result;",
			"}",
		])
		for helper in sorted(needed_helpers):
			operation, value_type = helper.split("_", maxsplit=1)
			c_type = C_TYPES[value_type]
			helper_name = f"eg_internal_{helper}"
			if value_type in FLOAT_TYPES:
				zero = "0.0f" if value_type == "f32" else "0.0"
				lines = [
					f"static {c_type} {helper_name}({c_type} a, {c_type} b) {{",
					f'    if (b == {zero}) {{ fputs("{value_type} division by zero\\n", stderr); exit(1); }}',
					"    return a / b;",
					"}",
				]
			else:
				is_signed = value_type.startswith("i") or value_type == "isize"
				width = value_type[1:] if value_type != "isize" else "PTR"
				if is_signed:
					check = f"b == 0 || (a == INT{width}_MIN && b == -1)"
				else:
					check = "b == 0"
				label = "division" if operation == "div" else "remainder"
				lines = [
					f"static {c_type} {helper_name}({c_type} a, {c_type} b) {{",
					f'    if ({check}) {{ fputs("{value_type} {label} error\\n", stderr); exit(1); }}',
					f"    return a {'/' if operation == 'div' else '%'} b;",
					"}",
				]
			output.extend([""] + lines)
		output.append("")
		for function in self.functions:
			output.append(self.function_signature(function) + ";")
		output.append("")
		for function in self.functions:
			output.extend(self.generate_function(function))
			output.append("")
		return "\n".join(output)

	def function_signature(self, function: Function) -> str:
		parameters = ", ".join(self.c_parameter(parameter) for parameter in function.parameters) or "void"
		return f"{C_TYPES[function.return_type]} {self.c_function(function.name)}({parameters})"

	def generate_function(self, function: Function) -> list[str]:
		lines = [self.function_signature(function) + " {"]
		lines.extend(self.generate_block(function.body, 1))
		lines.append("}")
		return lines

	def generate_block(self, statements: list[ast.stmt], depth: int) -> list[str]:
		lines: list[str] = []
		indent = "    " * depth
		for statement in statements:
			if isinstance(statement, ast.AnnAssign):
				assert isinstance(statement.target, ast.Name) and isinstance(statement.annotation, ast.Name)
				declaration = self.c_declaration(
					statement.annotation.id,
					self.c_variable(statement.target.id),
					bool(getattr(statement, "_eg_mutable", False)),
				)
				lines.append(f"{indent}{declaration} = {self.expression(statement.value)};")
			elif isinstance(statement, ast.Assign):
				target = statement.targets[0]
				assert isinstance(target, ast.Name)
				lines.append(f"{indent}{self.c_variable(target.id)} = {self.expression(statement.value)};")
			elif isinstance(statement, ast.Return):
				value = "" if statement.value is None else f" {self.expression(statement.value)}"
				lines.append(f"{indent}return{value};")
			elif isinstance(statement, ast.If):
				lines.append(f"{indent}if ({self.expression(statement.test)}) {{")
				lines.extend(self.generate_block(statement.body, depth + 1))
				if statement.orelse:
					lines.append(f"{indent}}} else {{")
					lines.extend(self.generate_block(statement.orelse, depth + 1))
				lines.append(f"{indent}}}")
			elif isinstance(statement, ast.While):
				lines.append(f"{indent}while ({self.expression(statement.test)}) {{")
				lines.extend(self.generate_block(statement.body, depth + 1))
				update = getattr(statement, "_eg_for_update", None)
				if update is not None:
					update_indent = "    " * (depth + 1)
					if isinstance(update, ast.Assign):
						target = update.targets[0]
						assert isinstance(target, ast.Name)
						lines.append(f"{update_indent}{self.c_variable(target.id)} = {self.expression(update.value)};")
					else:
						target_name = statement._eg_update_target
						lines.append(f"{update_indent}{self.c_variable(target_name)} = {self.expression(update)};")
				lines.append(f"{indent}}}")
			elif isinstance(statement, ast.Expr) and isinstance(statement.value, ast.Call):
				call = statement.value
				if isinstance(call.func, ast.Name) and call.func.id == "print":
					argument = call.args[0]
					argument_type = self.checker.expression_types[id(argument)]
					if argument_type == "bool":
						lines.append(f'{indent}printf("%s\\n", ({self.expression(argument)}) ? "true" : "false");')
					elif argument_type == "string":
						lines.append(f'{indent}printf("%s\\n", {self.expression(argument)});')
					elif argument_type == "char":
						lines.append(f'{indent}printf("%c\\n", {self.expression(argument)});')
					elif argument_type in FLOAT_TYPES:
						precision = 9 if argument_type == "f32" else 17
						lines.append(f'{indent}printf("%.{precision}g\\n", (double)({self.expression(argument)}));')
					else:
						format_macro = "PRIu" if argument_type.startswith("u") else "PRId"
						width = "PTR" if argument_type in {"isize", "usize"} else argument_type[1:]
						lines.append(f'{indent}printf("%" {format_macro}{width} "\\n", {self.expression(argument)});')
				else:
					lines.append(f"{indent}{self.expression(call)};")
		return lines

	def expression(self, expression: ast.expr) -> str:
		if isinstance(expression, ast.Constant):
			if isinstance(expression.value, bool):
				return "true" if expression.value else "false"
			if isinstance(expression.value, str):
				encoded = "".join(f"\\{byte:03o}" for byte in expression.value.encode("utf-8"))
				return f'"{encoded}"'
			value_type = getattr(expression, "_eg_type", "i32")
			if value_type.startswith("u") or value_type == "usize":
				suffix = "ULL" if value_type == "u64" else "U"
				if value_type == "usize":
					suffix = "ULL"
			elif value_type in {"i64", "isize"}:
				suffix = "LL"
			elif value_type == "f32":
				suffix = "f"
			else:
				suffix = ""
			if value_type == "char":
				suffix = ""
			return f"{expression.value}{suffix}"
		if isinstance(expression, ast.Name):
			return self.c_variable(expression.id)
		if isinstance(expression, ast.UnaryOp):
			operator = "!" if isinstance(expression.op, ast.Not) else "-"
			return f"({operator}{self.expression(expression.operand)})"
		if isinstance(expression, ast.BinOp):
			left = self.expression(expression.left)
			right = self.expression(expression.right)
			operand_type = self.checker.expression_types[id(expression.left)]
			if isinstance(expression.op, ast.Add) and operand_type == "string":
				return f"eg_internal_string_concat({left}, {right})"
			if isinstance(expression.op, (ast.Div, ast.Mod)):
				operation = "div" if isinstance(expression.op, ast.Div) else "mod"
				return f"eg_internal_{operation}_{operand_type}({left}, {right})"
			operator = {
				ast.Add: "+", ast.Sub: "-", ast.Mult: "*",
			}[type(expression.op)]
			return f"({left} {operator} {right})"
		if isinstance(expression, ast.BoolOp):
			operator = "&&" if isinstance(expression.op, ast.And) else "||"
			return "(" + f" {operator} ".join(self.expression(value) for value in expression.values) + ")"
		if isinstance(expression, ast.Compare):
			operator = {
				ast.Eq: "==", ast.NotEq: "!=", ast.Lt: "<", ast.LtE: "<=", ast.Gt: ">", ast.GtE: ">=",
			}[type(expression.ops[0])]
			if self.checker.expression_types[id(expression.left)] == "string":
				return f"(strcmp({self.expression(expression.left)}, {self.expression(expression.comparators[0])}) {operator} 0)"
			return f"({self.expression(expression.left)} {operator} {self.expression(expression.comparators[0])})"
		if isinstance(expression, ast.Call):
			assert isinstance(expression.func, ast.Name)
			arguments = ", ".join(self.expression(argument) for argument in expression.args)
			return f"{self.c_function(expression.func.id)}({arguments})"
		raise AssertionError(f"unhandled expression: {type(expression).__name__}")


def compile_source(source: str) -> str:
	functions = Parser(source).parse()
	names: set[str] = set()
	for function in functions:
		if function.name in names:
			raise CompileError(f"{function.line}: duplicate function {function.name!r}")
		names.add(function.name)
	checker = TypeChecker(functions)
	checker.check()
	return CGenerator(functions, checker).generate()


def main(argv: list[str] | None = None) -> int:
	argument_parser = argparse.ArgumentParser(description="Compile EasyGold source to C and build it with GCC.")
	argument_parser.add_argument("source", type=Path, help="source file containing EasyGold code")
	argument_parser.add_argument("-o", "--output", type=Path, help="output executable (default: source filename without extension)")
	argument_parser.add_argument("--run", action="store_true", help="run the executable after a successful build")
	arguments = argument_parser.parse_args(argv)

	try:
		source_text = arguments.source.read_text(encoding="utf-8")
		c_source = compile_source(source_text)
	except OSError as error:
		print(f"error: {error}", file=sys.stderr)
		return 1
	except CompileError as error:
		print(f"{arguments.source}:{error}", file=sys.stderr)
		return 1

	gcc = shutil.which("gcc")
	if gcc is None:
		print("error: gcc was not found; install GCC and ensure it is on PATH", file=sys.stderr)
		return 1

	c_path = arguments.source.with_suffix(".c")
	executable = arguments.output or arguments.source.with_suffix("")
	try:
		c_path.write_text(c_source, encoding="utf-8")
		result = subprocess.run(
			[gcc, "-std=c11", "-Wall", "-Wextra", "-fwrapv", str(c_path), "-o", str(executable)],
			check=False,
		)
	except OSError as error:
		print(f"error: could not invoke gcc: {error}", file=sys.stderr)
		return 1
	if result.returncode != 0:
		return result.returncode
	print(f"Built {executable} (generated {c_path})")
	if arguments.run:
		try:
			return subprocess.run([str(executable.resolve())], check=False).returncode
		except OSError as error:
			print(f"error: could not run {executable}: {error}", file=sys.stderr)
			return 1
	return 0


if __name__ == "__main__":
	raise SystemExit(main())

