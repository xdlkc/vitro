#[derive(Debug, Clone)]
enum CharMatcher {
    Literal(char),
    AnyNonNewline,
    Digit,
    NonDigit,
    Word,
    NonWord,
    Space,
    NonSpace,
    Class {
        negated: bool,
        ranges: Vec<(char, char)>,
        builtins: Vec<CharMatcher>,
    },
}

impl CharMatcher {
    fn matches(&self, ch: char) -> bool {
        match self {
            CharMatcher::Literal(c) => ch == *c,
            CharMatcher::AnyNonNewline => ch != '\n',
            CharMatcher::Digit => ch.is_ascii_digit(),
            CharMatcher::NonDigit => !ch.is_ascii_digit(),
            CharMatcher::Word => ch.is_ascii_alphanumeric() || ch == '_',
            CharMatcher::NonWord => !(ch.is_ascii_alphanumeric() || ch == '_'),
            CharMatcher::Space => ch.is_whitespace(),
            CharMatcher::NonSpace => !ch.is_whitespace(),
            CharMatcher::Class {
                negated,
                ranges,
                builtins,
            } => {
                let mut hit = false;
                for &(lo, hi) in ranges {
                    if ch >= lo && ch <= hi {
                        hit = true;
                        break;
                    }
                }
                if !hit {
                    for b in builtins {
                        if b.matches(ch) {
                            hit = true;
                            break;
                        }
                    }
                }
                if *negated { !hit } else { hit }
            }
        }
    }
}

#[derive(Debug, Clone)]
enum State {
    MatchChar(CharMatcher, usize),
    Split(usize, usize),
    AnchorStart(usize),
    AnchorEnd(usize),
    Accept,
}

#[derive(Debug, Clone)]
enum Ast {
    Empty,
    Matcher(CharMatcher),
    AnchorStart,
    AnchorEnd,
    Concat(Vec<Ast>),
    Alt(Vec<Ast>),
    Repeat {
        inner: Box<Ast>,
        min: usize,
        max: Option<usize>,
    },
}

struct Parser {
    chars: Vec<char>,
    pos: usize,
}

impl Parser {
    fn new(pattern: &str) -> Self {
        Self {
            chars: pattern.chars().collect(),
            pos: 0,
        }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn next(&mut self) -> Option<char> {
        let ch = self.chars.get(self.pos).copied()?;
        self.pos += 1;
        Some(ch)
    }

    fn parse(&mut self) -> Result<Ast, String> {
        let ast = self.parse_alt()?;
        if let Some(ch) = self.peek() {
            return Err(format!("unexpected `{ch}` in regex at position {}", self.pos));
        }
        Ok(ast)
    }

    fn parse_alt(&mut self) -> Result<Ast, String> {
        let mut branches = vec![self.parse_concat()?];
        while self.peek() == Some('|') {
            self.next();
            branches.push(self.parse_concat()?);
        }
        if branches.len() == 1 {
            Ok(branches.into_iter().next().unwrap())
        } else {
            Ok(Ast::Alt(branches))
        }
    }

    fn parse_concat(&mut self) -> Result<Ast, String> {
        let mut items = Vec::new();
        while let Some(ch) = self.peek() {
            if ch == ')' || ch == '|' {
                break;
            }
            items.push(self.parse_piece()?);
        }
        if items.is_empty() {
            Ok(Ast::Empty)
        } else if items.len() == 1 {
            Ok(items.into_iter().next().unwrap())
        } else {
            Ok(Ast::Concat(items))
        }
    }

    fn parse_piece(&mut self) -> Result<Ast, String> {
        let mut atom = self.parse_atom()?;
        while let Some(q) = self.peek() {
            let (min, max) = match q {
                '*' => (0, None),
                '+' => (1, None),
                '?' => (0, Some(1)),
                _ => break,
            };
            self.next();
            // Consume optional non-greedy '?' modifier cleanly.
            if self.peek() == Some('?') {
                self.next();
            }
            if matches!(atom, Ast::AnchorStart | Ast::AnchorEnd) {
                return Err("cannot quantify anchor `^` or `$`".to_string());
            }
            atom = Ast::Repeat {
                inner: Box::new(atom),
                min,
                max,
            };
        }
        Ok(atom)
    }

    fn parse_atom(&mut self) -> Result<Ast, String> {
        let Some(ch) = self.next() else {
            return Err("unexpected end of regex".to_string());
        };
        match ch {
            '*' | '+' | '?' => Err(format!("dangling quantifier `{ch}`")),
            '^' => Ok(Ast::AnchorStart),
            '$' => Ok(Ast::AnchorEnd),
            '.' => Ok(Ast::Matcher(CharMatcher::AnyNonNewline)),
            '(' => {
                // Support optional non-capturing group prefix `(?:...)`.
                if self.chars.get(self.pos) == Some(&'?')
                    && self.chars.get(self.pos + 1) == Some(&':')
                {
                    self.pos += 2;
                }
                let inner = self.parse_alt()?;
                if self.next() != Some(')') {
                    return Err("unclosed `(` in regex".to_string());
                }
                Ok(inner)
            }
            '[' => self.parse_class(),
            '\\' => self.parse_escape(),
            lit => Ok(Ast::Matcher(CharMatcher::Literal(lit))),
        }
    }

    fn parse_escape(&mut self) -> Result<Ast, String> {
        let Some(esc) = self.next() else {
            return Err("trailing `\\` in regex".to_string());
        };
        let matcher = match esc {
            'd' => CharMatcher::Digit,
            'D' => CharMatcher::NonDigit,
            'w' => CharMatcher::Word,
            'W' => CharMatcher::NonWord,
            's' => CharMatcher::Space,
            'S' => CharMatcher::NonSpace,
            'n' => CharMatcher::Literal('\n'),
            'r' => CharMatcher::Literal('\r'),
            't' => CharMatcher::Literal('\t'),
            other => CharMatcher::Literal(other),
        };
        Ok(Ast::Matcher(matcher))
    }

    fn parse_class(&mut self) -> Result<Ast, String> {
        let negated = if self.peek() == Some('^') {
            self.next();
            true
        } else {
            false
        };

        let mut ranges = Vec::new();
        let mut builtins = Vec::new();
        let mut first = true;

        loop {
            let Some(ch) = self.next() else {
                return Err("unclosed `[` character class in regex".to_string());
            };
            if ch == ']' && !first {
                break;
            }
            first = false;

            if ch == '\\' {
                let Some(esc) = self.next() else {
                    return Err("trailing `\\` inside character class".to_string());
                };
                match esc {
                    'd' => builtins.push(CharMatcher::Digit),
                    'D' => builtins.push(CharMatcher::NonDigit),
                    'w' => builtins.push(CharMatcher::Word),
                    'W' => builtins.push(CharMatcher::NonWord),
                    's' => builtins.push(CharMatcher::Space),
                    'S' => builtins.push(CharMatcher::NonSpace),
                    'n' => self.maybe_push_range('\n', &mut ranges)?,
                    'r' => self.maybe_push_range('\r', &mut ranges)?,
                    't' => self.maybe_push_range('\t', &mut ranges)?,
                    other => self.maybe_push_range(other, &mut ranges)?,
                }
            } else {
                self.maybe_push_range(ch, &mut ranges)?;
            }
        }

        Ok(Ast::Matcher(CharMatcher::Class {
            negated,
            ranges,
            builtins,
        }))
    }

    fn maybe_push_range(
        &mut self,
        start: char,
        ranges: &mut Vec<(char, char)>,
    ) -> Result<(), String> {
        if self.peek() == Some('-') && self.chars.get(self.pos + 1).is_some_and(|&c| c != ']') {
            self.next(); // consume '-'
            let end = match self.next() {
                Some('\\') => match self.next() {
                    Some('n') => '\n',
                    Some('r') => '\r',
                    Some('t') => '\t',
                    Some(c) => c,
                    None => return Err("trailing `\\` in character range".to_string()),
                },
                Some(c) => c,
                None => return Err("unterminated character class range".to_string()),
            };
            if start > end {
                return Err(format!("invalid character class range `{start}-{end}`"));
            }
            ranges.push((start, end));
        } else {
            ranges.push((start, start));
        }
        Ok(())
    }
}

pub struct Nfa {
    states: Vec<State>,
    start: usize,
}

struct Compiler {
    states: Vec<State>,
}

impl Compiler {
    fn new() -> Self {
        Self { states: Vec::new() }
    }

    fn push_state(&mut self, state: State) -> usize {
        let id = self.states.len();
        self.states.push(state);
        id
    }

    /// Compiles `ast` into a fragment ending at `exit_state`, returning the entry state index.
    fn compile_into(&mut self, ast: &Ast, exit_state: usize) -> usize {
        match ast {
            Ast::Empty => exit_state,
            Ast::Matcher(m) => self.push_state(State::MatchChar(m.clone(), exit_state)),
            Ast::AnchorStart => self.push_state(State::AnchorStart(exit_state)),
            Ast::AnchorEnd => self.push_state(State::AnchorEnd(exit_state)),
            Ast::Concat(items) => {
                let mut cur_exit = exit_state;
                for item in items.iter().rev() {
                    cur_exit = self.compile_into(item, cur_exit);
                }
                cur_exit
            }
            Ast::Alt(branches) => {
                let mut iter = branches.iter().rev();
                let last = iter.next().expect("non-empty branches");
                let mut cur = self.compile_into(last, exit_state);
                for br in iter {
                    let lhs = self.compile_into(br, exit_state);
                    cur = self.push_state(State::Split(lhs, cur));
                }
                cur
            }
            Ast::Repeat { inner, min, max } => match (*min, *max) {
                (0, Some(1)) => {
                    let lhs = self.compile_into(inner, exit_state);
                    self.push_state(State::Split(lhs, exit_state))
                }
                (0, None) => {
                    let split = self.push_state(State::Split(0, exit_state));
                    let body = self.compile_into(inner, split);
                    self.states[split] = State::Split(body, exit_state);
                    split
                }
                (1, None) => {
                    let split = self.push_state(State::Split(0, exit_state));
                    let body = self.compile_into(inner, split);
                    self.states[split] = State::Split(body, exit_state);
                    body
                }
                _ => exit_state,
            },
        }
    }
}

struct StepBuf<'a> {
    visited: &'a mut [u32],
    epoch: u32,
    states: &'a mut Vec<usize>,
    has_accept: bool,
}

impl Nfa {
    pub fn compile(pattern: &str) -> Result<Self, String> {
        let ast = Parser::new(pattern).parse()?;
        let mut compiler = Compiler::new();
        let accept = compiler.push_state(State::Accept);
        let start = compiler.compile_into(&ast, accept);
        Ok(Self {
            states: compiler.states,
            start,
        })
    }

    fn add_state(&self, state_id: usize, pos: usize, text_len: usize, buf: &mut StepBuf<'_>) {
        let mut stack = vec![state_id];
        while let Some(id) = stack.pop() {
            if buf.visited[id] == buf.epoch {
                continue;
            }
            buf.visited[id] = buf.epoch;
            match &self.states[id] {
                State::Split(a, b) => {
                    stack.push(*b);
                    stack.push(*a);
                }
                State::AnchorStart(next) => {
                    if pos == 0 {
                        stack.push(*next);
                    }
                }
                State::AnchorEnd(next) => {
                    if pos == text_len {
                        stack.push(*next);
                    }
                }
                State::MatchChar(_, _) => {
                    buf.states.push(id);
                }
                State::Accept => {
                    buf.has_accept = true;
                }
            }
        }
    }

    pub fn is_match(&self, text: &str) -> bool {
        let chars: Vec<char> = text.chars().collect();
        let text_len = chars.len();
        let mut visited = vec![0u32; self.states.len()];
        let mut curr = Vec::with_capacity(self.states.len());
        let mut next = Vec::with_capacity(self.states.len());

        for pos in 0..=text_len {
            let cur_epoch = (pos as u32) + 1;
            {
                let mut buf = StepBuf {
                    visited: &mut visited,
                    epoch: cur_epoch,
                    states: &mut curr,
                    has_accept: false,
                };
                self.add_state(self.start, pos, text_len, &mut buf);
                if buf.has_accept {
                    return true;
                }
            }
            let Some(&ch) = chars.get(pos) else {
                break;
            };
            let next_epoch = cur_epoch + 1;
            next.clear();
            let mut buf = StepBuf {
                visited: &mut visited,
                epoch: next_epoch,
                states: &mut next,
                has_accept: false,
            };
            for &id in &curr {
                if let State::MatchChar(matcher, target) = &self.states[id]
                    && matcher.matches(ch)
                {
                    self.add_state(*target, pos + 1, text_len, &mut buf);
                    if buf.has_accept {
                        return true;
                    }
                }
            }
            std::mem::swap(&mut curr, &mut next);
        }
        false
    }

    fn match_longest_at(
        &self,
        chars: &[char],
        start: usize,
        visited: &mut [u32],
        epoch: &mut u32,
        curr: &mut Vec<usize>,
        next: &mut Vec<usize>,
    ) -> Option<usize> {
        let text_len = chars.len();
        *epoch += 1;
        curr.clear();
        let mut best_end = {
            let mut buf = StepBuf {
                visited,
                epoch: *epoch,
                states: curr,
                has_accept: false,
            };
            self.add_state(self.start, start, text_len, &mut buf);
            if buf.has_accept { Some(start) } else { None }
        };

        for (pos, &ch) in chars.iter().enumerate().skip(start) {
            if curr.is_empty() {
                break;
            }
            *epoch += 1;
            next.clear();
            let step_accept = {
                let mut buf = StepBuf {
                    visited,
                    epoch: *epoch,
                    states: next,
                    has_accept: false,
                };
                for &id in curr.iter() {
                    if let State::MatchChar(matcher, target) = &self.states[id]
                        && matcher.matches(ch)
                    {
                        self.add_state(*target, pos + 1, text_len, &mut buf);
                    }
                }
                buf.has_accept
            };
            std::mem::swap(curr, next);
            if step_accept {
                best_end = Some(pos + 1);
            }
        }
        best_end
    }

    pub fn find(&self, text: &str) -> Option<String> {
        let chars: Vec<char> = text.chars().collect();
        let byte_offsets = char_byte_offsets(text, chars.len());
        let mut visited = vec![0u32; self.states.len()];
        let mut epoch = 0u32;
        let mut curr = Vec::with_capacity(self.states.len());
        let mut next = Vec::with_capacity(self.states.len());

        for start in 0..=chars.len() {
            if let Some(end) =
                self.match_longest_at(&chars, start, &mut visited, &mut epoch, &mut curr, &mut next)
            {
                return Some(text[byte_offsets[start]..byte_offsets[end]].to_string());
            }
        }
        None
    }

    pub fn find_all(&self, text: &str) -> Vec<String> {
        let chars: Vec<char> = text.chars().collect();
        let byte_offsets = char_byte_offsets(text, chars.len());
        let mut visited = vec![0u32; self.states.len()];
        let mut epoch = 0u32;
        let mut curr = Vec::with_capacity(self.states.len());
        let mut next = Vec::with_capacity(self.states.len());
        let mut matches = Vec::new();

        let mut pos = 0usize;
        while pos <= chars.len() {
            if let Some(end) =
                self.match_longest_at(&chars, pos, &mut visited, &mut epoch, &mut curr, &mut next)
            {
                matches.push(text[byte_offsets[pos]..byte_offsets[end]].to_string());
                pos = if end > pos { end } else { pos + 1 };
            } else {
                pos += 1;
            }
        }
        matches
    }

    pub fn replace_all(&self, text: &str, replacement: &str) -> String {
        let chars: Vec<char> = text.chars().collect();
        let mut visited = vec![0u32; self.states.len()];
        let mut epoch = 0u32;
        let mut curr = Vec::with_capacity(self.states.len());
        let mut next = Vec::with_capacity(self.states.len());
        let mut out = String::with_capacity(text.len());

        let mut pos = 0usize;
        while pos <= chars.len() {
            if let Some(end) =
                self.match_longest_at(&chars, pos, &mut visited, &mut epoch, &mut curr, &mut next)
            {
                out.push_str(replacement);
                if end > pos {
                    pos = end;
                } else {
                    if pos < chars.len() {
                        out.push(chars[pos]);
                    }
                    pos += 1;
                }
            } else {
                if pos < chars.len() {
                    out.push(chars[pos]);
                }
                pos += 1;
            }
        }
        out
    }
}

fn char_byte_offsets(text: &str, char_len: usize) -> Vec<usize> {
    let mut offsets = Vec::with_capacity(char_len + 1);
    for (byte_idx, _) in text.char_indices() {
        offsets.push(byte_idx);
    }
    offsets.push(text.len());
    offsets
}
