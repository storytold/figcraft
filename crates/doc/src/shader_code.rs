//! Shader code: the source of a code shader ([`crate::ShaderPattern::Code`]), read and checked
//! into a short list of steps that the renderer runs once for every pixel.
//!
//! A source is a number worked out at each point, from 0 (the shader's first colour) to 1 (its
//! second), clamped:
//!
//! ```text
//! // Rings that drift outwards.
//! let r = length(x, y);
//! 0.5 + 0.5 * sin(tau * (r - speed * time))
//! ```
//!
//! - Inputs: `x`, `y` (the point, about the layer's centre, turned by the shader's angle, in
//!   periods of its scale), `time` (seconds) and `pointer.x`, `pointer.y` (the pointer, in the same
//!   units as `x` and `y`). A still drawing has `time` 0 and the pointer at the centre.
//! - Named parameters: the shader's [`crate::ShaderParam`]s, by name.
//! - Constants `pi` and `tau`; numbers such as `2`, `0.5`, `1e-3`.
//! - Operators, loosest first: `+` `-`, `*` `/` `%`, unary `-`; brackets group.
//! - Functions: see [`ShaderFn`].
//! - `let name = value;` names a value for the lines after it; `//` starts a comment.
//!
//! There are no loops: every pixel takes the same number of steps, and a source that would take
//! more than [`MAX_SHADER_OPS`] is refused, so no file can stall the canvas.

use crate::ShaderParam;
use crate::proto::ExprError;

/// Longest source read (characters).
pub const MAX_SHADER_SOURCE: usize = 4_000;
/// The most steps a source may take for one pixel.
pub const MAX_SHADER_OPS: usize = 256;
/// The most values a source holds at once while it works (nesting).
pub const MAX_SHADER_STACK: usize = 32;
/// The most `let` names a source may give.
pub const MAX_SHADER_LETS: usize = 32;
/// The most named parameters a shader may carry (more are refused).
pub const MAX_SHADER_PARAMS: usize = 32;

/// A value the renderer supplies for every pixel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShaderInput {
    X,
    Y,
    Time,
    PointerX,
    PointerY,
}

impl ShaderInput {
    pub const ALL: [ShaderInput; 5] = [ShaderInput::X, ShaderInput::Y, ShaderInput::Time, ShaderInput::PointerX, ShaderInput::PointerY];

    /// The input's name in a source.
    pub fn name(self) -> &'static str {
        match self {
            ShaderInput::X => "x",
            ShaderInput::Y => "y",
            ShaderInput::Time => "time",
            ShaderInput::PointerX => "pointer.x",
            ShaderInput::PointerY => "pointer.y",
        }
    }
}

macro_rules! shader_fns {
    ($($v:ident $name:literal $arity:literal),* $(,)?) => {
        /// The functions a source can call.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum ShaderFn { $($v),* }

        impl ShaderFn {
            pub const ALL: &[ShaderFn] = &[$(ShaderFn::$v),*];
            /// The function's name in a source.
            pub fn name(self) -> &'static str {
                match self { $(ShaderFn::$v => $name),* }
            }
            /// How many values it takes.
            pub fn arity(self) -> usize {
                match self { $(ShaderFn::$v => $arity),* }
            }
        }
    };
}

shader_fns! {
    Sin "sin" 1, Cos "cos" 1, Tan "tan" 1, Asin "asin" 1, Acos "acos" 1, Atan "atan" 1,
    Atan2 "atan2" 2, Sqrt "sqrt" 1, Exp "exp" 1, Ln "ln" 1, Pow "pow" 2, Abs "abs" 1,
    Sign "sign" 1, Floor "floor" 1, Ceil "ceil" 1, Round "round" 1, Fract "fract" 1,
    Min "min" 2, Max "max" 2, Clamp "clamp" 3, Mix "mix" 3, Step "step" 2,
    Smoothstep "smoothstep" 3, Length "length" 2,
}

/// One step of a checked source, run on a stack of numbers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ShaderOp {
    /// Push a number (a literal, a constant or a parameter's value).
    Const(f64),
    Input(ShaderInput),
    /// Push the value of `let` number `n`.
    Load(usize),
    /// Pop into `let` number `n`.
    Store(usize),
    Neg,
    Add,
    Sub,
    Mul,
    Div,
    /// The remainder of a division, with the divisor's sign (`-1 % 3` is 2).
    Rem,
    Call(ShaderFn),
}

/// A source that has been read and checked: at most [`MAX_SHADER_OPS`] steps that leave one number
/// on a stack never deeper than [`MAX_SHADER_STACK`].
#[derive(Clone, Debug, PartialEq)]
pub struct ShaderProgram {
    ops: Vec<ShaderOp>,
    lets: usize,
}

impl ShaderProgram {
    /// Read and check `source`, with `params` by name: why it can't be drawn otherwise (a
    /// syntax error, an unknown name, or more steps than the budget allows).
    pub fn compile(source: &str, params: &[ShaderParam]) -> Result<ShaderProgram, ExprError> {
        Self::check(source, params).map_err(|e| ExprError { message: e.message(), at: e.at })
    }

    /// [`Self::compile`], with why as a [`ShaderError`] (its text to translate and its values).
    pub fn check(source: &str, params: &[ShaderParam]) -> Result<ShaderProgram, ShaderError> {
        // Counted before the source is copied, so a huge one costs nothing more.
        if source.chars().nth(MAX_SHADER_SOURCE).is_some() {
            return Err(fail("Keep shader code under {max} characters", 0).with("max", MAX_SHADER_SOURCE));
        }
        if params.len() > MAX_SHADER_PARAMS {
            return Err(fail("Use at most {max} parameters", 0).with("max", MAX_SHADER_PARAMS));
        }
        let s: Vec<char> = source.chars().collect();
        for (k, p) in params.iter().enumerate() {
            let name = &p.name;
            let problem = if !is_name(name) {
                fail("`{name}` can't name a parameter: use letters, digits and _", 0)
            } else if reserved(name) {
                fail("`{name}` is already a name in shader code: rename the parameter", 0)
            } else if params.get(..k).is_some_and(|before| before.iter().any(|q| q.name == *name)) {
                fail("Two parameters are named `{name}`", 0)
            } else {
                continue;
            };
            return Err(problem.with("name", name));
        }
        let mut p = Parser { s, i: 0, params, lets: Vec::new(), ops: Vec::new() };
        p.program()?;
        let program = ShaderProgram { ops: p.ops, lets: p.lets.len() };
        program.check_stack()?;
        Ok(program)
    }

    /// The steps, in order.
    pub fn ops(&self) -> &[ShaderOp] {
        &self.ops
    }

    /// How many `let` values the steps keep.
    pub fn lets(&self) -> usize {
        self.lets
    }

    /// Whether the steps read `input`.
    pub fn reads(&self, input: ShaderInput) -> bool {
        self.ops.contains(&ShaderOp::Input(input))
    }

    fn check_stack(&self) -> Result<(), ShaderError> {
        let mut depth = 0usize;
        for op in &self.ops {
            let (pops, pushes) = match op {
                ShaderOp::Const(_) | ShaderOp::Input(_) | ShaderOp::Load(_) => (0, 1),
                ShaderOp::Store(_) => (1, 0),
                ShaderOp::Neg => (1, 1),
                ShaderOp::Add | ShaderOp::Sub | ShaderOp::Mul | ShaderOp::Div | ShaderOp::Rem => (2, 1),
                ShaderOp::Call(f) => (f.arity(), 1),
            };
            depth = depth.saturating_sub(pops) + pushes;
            if depth > MAX_SHADER_STACK {
                return Err(fail("The shader code is nested too deeply", 0));
            }
        }
        Ok(())
    }
}

/// Why shader code can't be drawn: an English `template` (a translation key) with `{name}`
/// placeholders, their values, and the character where it went wrong.
#[derive(Clone, Debug, PartialEq)]
pub struct ShaderError {
    pub template: &'static str,
    pub args: Vec<(&'static str, String)>,
    pub at: usize,
}

impl ShaderError {
    fn with(mut self, key: &'static str, value: impl std::fmt::Display) -> Self {
        self.args.push((key, value.to_string()));
        self
    }

    /// The English text, with the values in.
    pub fn message(&self) -> String {
        self.args.iter().fold(self.template.to_string(), |m, (k, v)| m.replace(&format!("{{{k}}}"), v))
    }
}

/// A [`ShaderError`] at character `at`. Every template is a literal here, so the interface's
/// catalog check finds each one (`fail(` in this file).
fn fail(template: &'static str, at: usize) -> ShaderError {
    ShaderError { template, args: Vec::new(), at }
}

/// The names `source` reads that the language doesn't give: its parameters, in the order they
/// first appear (not its `let` names, inputs, constants or functions).
pub fn shader_param_names(source: &str) -> Vec<String> {
    // Code past the length limit is refused whole (`ShaderProgram::check` says so): not read.
    if source.chars().nth(MAX_SHADER_SOURCE).is_some() {
        return Vec::new();
    }
    let s: Vec<char> = source.chars().collect();
    let word = |from: usize| -> String { s.iter().skip(from).take_while(|c| c.is_ascii_alphanumeric() || **c == '_').collect() };
    // (name, follows `let`, is called).
    let mut words: Vec<(String, bool, bool)> = Vec::new();
    let mut i = 0;
    while let Some(&c) = s.get(i) {
        if c == '/' && s.get(i + 1) == Some(&'/') {
            while s.get(i).is_some_and(|c| *c != '\n') {
                i += 1;
            }
        } else if c.is_ascii_digit() || c == '.' {
            // A number, with any exponent (`1e-3`), isn't a name.
            i += 1;
            while let Some(&d) = s.get(i) {
                let sign = matches!(d, '+' | '-') && matches!(s.get(i - 1), Some('e' | 'E')) && s.get(i - 2).is_some_and(char::is_ascii_digit);
                if !(d.is_ascii_alphanumeric() || d == '.' || sign) {
                    break;
                }
                i += 1;
            }
        } else if c.is_ascii_alphabetic() || c == '_' {
            let w = word(i);
            i += w.chars().count();
            if w == "pointer" && s.get(i) == Some(&'.') {
                i += 1 + word(i + 1).chars().count();
            }
            let called = s.iter().skip(i).find(|c| !c.is_whitespace()) == Some(&'(');
            let after_let = words.last().is_some_and(|(prev, ..)| prev == "let");
            words.push((w, after_let, called));
        } else {
            i += 1;
        }
    }
    let lets: Vec<&str> = words.iter().filter(|w| w.1).map(|w| w.0.as_str()).collect();
    let mut names: Vec<String> = Vec::new();
    for (w, after_let, called) in &words {
        if !after_let && !called && !reserved(w) && !lets.contains(&w.as_str()) && !names.contains(w) {
            names.push(w.clone());
        }
    }
    names
}

/// Letters, digits and `_`, not starting with a digit.
fn is_name(name: &str) -> bool {
    name.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_') && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// A name the language already gives a meaning.
fn reserved(name: &str) -> bool {
    matches!(name, "let" | "pi" | "tau" | "pointer")
        || ShaderInput::ALL.iter().any(|i| i.name() == name)
        || ShaderFn::ALL.iter().any(|f| f.name() == name)
}

type Step = Result<(), ShaderError>;

struct Parser<'a> {
    s: Vec<char>,
    i: usize,
    params: &'a [ShaderParam],
    lets: Vec<String>,
    ops: Vec<ShaderOp>,
}

impl Parser<'_> {
    fn peek(&self, k: usize) -> Option<char> {
        self.s.get(self.i + k).copied()
    }

    /// Why the code can't be drawn, here.
    fn fail(&self, template: &'static str) -> ShaderError {
        fail(template, self.i)
    }

    /// Skip whitespace and `//` comments.
    fn ws(&mut self) {
        loop {
            match (self.peek(0), self.peek(1)) {
                (Some(c), _) if c.is_whitespace() => self.i += 1,
                (Some('/'), Some('/')) => {
                    while self.peek(0).is_some_and(|c| c != '\n') {
                        self.i += 1;
                    }
                }
                _ => return,
            }
        }
    }

    fn emit(&mut self, op: ShaderOp) -> Step {
        if self.ops.len() >= MAX_SHADER_OPS {
            return Err(self.fail("This shader takes more than {max} steps for every pixel: make it simpler").with("max", MAX_SHADER_OPS));
        }
        self.ops.push(op);
        Ok(())
    }

    fn deeper(&self, depth: usize) -> Result<usize, ShaderError> {
        if depth >= MAX_SHADER_STACK * 4 { Err(self.fail("The shader code is nested too deeply")) } else { Ok(depth + 1) }
    }

    /// A name starting here (`pointer.x` reads as one), without moving past it.
    fn name_here(&self) -> Option<String> {
        let ident = |from: usize| -> String {
            let first = self.s.get(from).copied().filter(|c| c.is_ascii_alphabetic() || *c == '_');
            first.map_or_else(String::new, |_| self.s.iter().skip(from).take_while(|c| c.is_ascii_alphanumeric() || **c == '_').collect())
        };
        let word = ident(self.i);
        if word.is_empty() {
            return None;
        }
        if word == "pointer" && self.s.get(self.i + word.len()) == Some(&'.') {
            let field = ident(self.i + word.len() + 1);
            return Some(format!("{word}.{field}"));
        }
        Some(word)
    }

    fn program(&mut self) -> Step {
        loop {
            self.ws();
            if self.peek(0).is_none() {
                return Err(if self.lets.is_empty() { self.fail("Type shader code") } else { self.fail("End with the value to draw") });
            }
            if self.name_here().as_deref() != Some("let") {
                break;
            }
            self.let_line()?;
        }
        self.expr(0)?;
        self.ws();
        if self.peek(0) == Some(';') {
            self.i += 1;
            self.ws();
        }
        match self.peek(0) {
            None => Ok(()),
            Some(')') => Err(self.fail("Unexpected ): there's no ( to close")),
            Some(_) if self.name_here().is_some() => Err(self.fail("Add an operator, or `;` after a `let` line")),
            Some(c) => Err(self.fail("Unexpected {char}").with("char", c)),
        }
    }

    /// `let name = value;`
    fn let_line(&mut self) -> Step {
        self.i += 3;
        self.ws();
        let at = self.i;
        let Some(name) = self.name_here() else { return Err(self.fail("Name the value after `let`")) };
        if reserved(&name) || self.params.iter().any(|p| p.name == name) || self.lets.contains(&name) {
            return Err(fail("`{name}` is already a name: choose another", at).with("name", name));
        }
        if self.lets.len() >= MAX_SHADER_LETS {
            return Err(fail("Use at most {max} `let` names", at).with("max", MAX_SHADER_LETS));
        }
        self.i += name.chars().count();
        self.ws();
        if self.peek(0) != Some('=') {
            return Err(self.fail("Add `=` after `let {name}`").with("name", name));
        }
        self.i += 1;
        self.expr(0)?;
        self.ws();
        if self.peek(0) != Some(';') {
            return Err(self.fail("End the `let` line with `;`"));
        }
        self.i += 1;
        self.emit(ShaderOp::Store(self.lets.len()))?;
        self.lets.push(name);
        Ok(())
    }

    /// Left-to-right operators of one level.
    fn level(&mut self, depth: usize, ops: &[(char, ShaderOp)], next: fn(&mut Self, usize) -> Step) -> Step {
        let d = self.deeper(depth)?;
        next(self, d)?;
        loop {
            self.ws();
            let Some((_, op)) = ops.iter().find(|(c, _)| self.peek(0) == Some(*c)) else { return Ok(()) };
            self.i += 1;
            next(self, d)?;
            self.emit(*op)?;
        }
    }

    fn expr(&mut self, depth: usize) -> Step {
        self.level(depth, &[('+', ShaderOp::Add), ('-', ShaderOp::Sub)], Self::product)
    }

    fn product(&mut self, depth: usize) -> Step {
        self.level(depth, &[('*', ShaderOp::Mul), ('/', ShaderOp::Div), ('%', ShaderOp::Rem)], Self::unary)
    }

    fn unary(&mut self, depth: usize) -> Step {
        let d = self.deeper(depth)?;
        self.ws();
        if self.peek(0) == Some('-') {
            self.i += 1;
            self.unary(d)?;
            return self.emit(ShaderOp::Neg);
        }
        self.primary(d)
    }

    fn primary(&mut self, depth: usize) -> Step {
        let d = self.deeper(depth)?;
        self.ws();
        let Some(c) = self.peek(0) else { return Err(self.fail("Something is missing at the end")) };
        if c == '(' {
            self.i += 1;
            self.expr(d)?;
            self.ws();
            if self.peek(0) != Some(')') {
                return Err(self.fail("Add a closing )"));
            }
            self.i += 1;
            return Ok(());
        }
        if c.is_ascii_digit() || c == '.' {
            let n = self.number()?;
            return self.emit(ShaderOp::Const(n));
        }
        let at = self.i;
        let Some(name) = self.name_here() else { return Err(self.fail("Unexpected {char}").with("char", c)) };
        self.i += name.chars().count();
        let mut after = self.i;
        while self.s.get(after).is_some_and(|c| c.is_whitespace()) {
            after += 1;
        }
        if self.s.get(after) == Some(&'(') {
            self.i = after + 1;
            return self.call(&name, at, d);
        }
        let op = if let Some(k) = self.lets.iter().position(|l| *l == name) {
            ShaderOp::Load(k)
        } else if let Some(p) = self.params.iter().find(|p| p.name == name) {
            ShaderOp::Const(p.value)
        } else if let Some(input) = ShaderInput::ALL.into_iter().find(|i| i.name() == name) {
            ShaderOp::Input(input)
        } else if name == "pi" {
            ShaderOp::Const(std::f64::consts::PI)
        } else if name == "tau" {
            ShaderOp::Const(std::f64::consts::TAU)
        } else if ShaderFn::ALL.iter().any(|f| f.name() == name) {
            return Err(fail("Call `{name}` with its values in brackets", at).with("name", name));
        } else {
            return Err(fail("No input, parameter or value named `{name}`", at).with("name", name));
        };
        self.emit(op)
    }

    /// The values of function `name` up to its `)` (the `(` is read).
    fn call(&mut self, name: &str, at: usize, depth: usize) -> Step {
        let Some(f) = ShaderFn::ALL.iter().copied().find(|f| f.name() == name) else {
            return Err(fail("No function named `{name}`", at).with("name", name));
        };
        let mut n = 0;
        self.ws();
        if self.peek(0) != Some(')') {
            loop {
                self.expr(depth)?;
                n += 1;
                self.ws();
                if self.peek(0) != Some(',') {
                    break;
                }
                self.i += 1;
            }
        }
        if self.peek(0) != Some(')') {
            return Err(self.fail("Add a closing ) or a , between values"));
        }
        self.i += 1;
        let want = f.arity();
        if n != want {
            let e = if want == 1 { fail("`{name}` takes 1 value, not {n}", at) } else { fail("`{name}` takes {want} values, not {n}", at) };
            return Err(e.with("name", name).with("want", want).with("n", n));
        }
        self.emit(ShaderOp::Call(f))
    }

    /// The characters `ok` accepts from here.
    fn take(&mut self, ok: impl Fn(char) -> bool) -> String {
        let mut out = String::new();
        while let Some(c) = self.peek(0).filter(|c| ok(*c)) {
            out.push(c);
            self.i += 1;
        }
        out
    }

    fn number(&mut self) -> Result<f64, ShaderError> {
        let start = self.i;
        let mut text = self.take(|c| c.is_ascii_digit() || c == '.');
        // An exponent: 1e3, 2.5E-4.
        let lead = if matches!(self.peek(1), Some('+' | '-')) { 2 } else { 1 };
        if matches!(self.peek(0), Some('e' | 'E')) && self.peek(lead).is_some_and(|c| c.is_ascii_digit()) {
            text.extend(self.s.iter().skip(self.i).take(lead));
            self.i += lead;
            text += &self.take(|c| c.is_ascii_digit());
        }
        match text.parse::<f64>() {
            Ok(n) if n.is_finite() => Ok(n),
            _ => Err(fail("`{text}` isn't a number", start).with("text", text)),
        }
    }
}
