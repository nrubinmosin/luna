//! A bounded lexical check, not a shell evaluator. We can recognize ordinary
//! command lists without pretending that an expanded word is a Docker argv.

mod wrapper;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Dialect {
    Bash,
    PowerShell,
    Cmd,
}

pub(super) enum Action {
    Other,
    Docker(DockerCommand),
    Ambiguous,
}

pub(super) struct DockerCommand {
    pub words: Vec<String>,
    pub disguised: bool,
}

#[derive(Default)]
struct Word {
    text: String,
    dynamic: bool,
    escaped: bool,
    quoted_parts: u8,
}

enum Token {
    Word(Word),
    Boundary,
    Redirect,
}

pub(super) fn classify(input: &str, shell: Dialect) -> Action {
    classify_at(input, shell, 4)
}

pub(super) fn mentions_engine(input: &str) -> bool {
    // This is a fallback signal for an unreadable command, never argv.
    // Leave ordinary line breaks and separators intact.
    let mut normalized = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' | '`' => {
                let _ = chars.next_if_eq(&'\r');
                let _ = chars.next_if_eq(&'\n');
            }
            '\'' | '"' | '‘' | '’' | '“' | '”' => {}
            c => normalized.push(c.to_ascii_lowercase()),
        }
    }
    ["docker", "podman", "nerdctl", "docker.sock", "docker_host", "docker_context"].iter().any(|needle| normalized.contains(needle))
}

fn classify_at(input: &str, shell: Dialect, depth: u8) -> Action {
    let Some(tokens) = tokenize(input, shell) else { return Action::Ambiguous };
    let mut docker = None;
    let mut structured = false;
    let mut redirect = false;
    let mut command = Vec::new();
    for token in tokens.into_iter().chain([Token::Boundary]) {
        match token {
            Token::Word(_) if redirect => redirect = false,
            Token::Word(word) => command.push(word),
            Token::Redirect if !redirect => {
                structured = true;
                redirect = true;
            }
            Token::Boundary if !redirect => {
                if !command.is_empty() {
                    match classify_words(&command, shell, depth) {
                        Action::Other if docker.is_none() => {}
                        Action::Docker(argv) if !structured && docker.is_none() => docker = Some(argv),
                        _ => return Action::Ambiguous,
                    }
                }
                command.clear();
                structured = true;
            }
            _ => return Action::Ambiguous,
        }
    }
    docker.map_or(Action::Other, Action::Docker)
}

fn classify_words(words: &[Word], shell: Dialect, depth: u8) -> Action {
    let Some((exe, args)) = words.split_first() else { return Action::Ambiguous };
    if exe.dynamic || !plain_executable(&exe.text) {
        return Action::Ambiguous;
    }
    if is_docker(&exe.text) {
        if words.iter().any(|w| w.dynamic || w.text == "--%") {
            return Action::Ambiguous;
        }
        return Action::Docker(DockerCommand {
            words: words.iter().map(|w| w.text.clone()).collect(),
            disguised: exe.escaped || exe.quoted_parts > 1,
        });
    }
    let word = basename(&exe.text).to_ascii_lowercase();
    if let Some(native) = word.strip_suffix(".exe") {
        wrapper::in_other_context(wrapper::classify(native, args, shell, depth))
    } else {
        wrapper::classify(&word, args, shell, depth)
    }
}

fn basename(word: &str) -> &str {
    word.rsplit(['/', '\\']).next().unwrap_or(word)
}

fn is_docker(word: &str) -> bool {
    ["docker", "docker-compose", "docker.exe", "docker-compose.exe"].iter().any(|name| basename(word).eq_ignore_ascii_case(name))
}

fn plain_executable(word: &str) -> bool {
    !word.is_empty() && !word.starts_with('-') && word.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_./:\\".contains(&b))
}

fn tokenize(input: &str, shell: Dialect) -> Option<Vec<Token>> {
    let ps = shell == Dialect::PowerShell;
    let cmd = shell == Dialect::Cmd;
    let escape = match shell {
        Dialect::Bash => '\\',
        Dialect::PowerShell => '`',
        Dialect::Cmd => '^',
    };
    let mut tokens = Vec::new();
    let mut word = None::<Word>;
    let mut quote = None;
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        // CMD expands these even inside quotes. The expansion can insert
        // command separators, so treating them as one dynamic argument is
        // not enough to prove the surrounding list is safe.
        if cmd && matches!(c, '%' | '!') {
            return None;
        }
        if c == escape && quote != Some('\'') {
            let next = chars.next()?;
            if next == '\n' || (next == '\r' && ps && chars.next_if_eq(&'\n').is_some()) {
                if let Some(word) = &mut word {
                    word.escaped = true;
                }
                continue;
            }
            if next.is_control() {
                return None;
            }
            let word = word.get_or_insert_with(Default::default);
            word.escaped = true;
            word.dynamic |= quote == Some('"') || (ps && matches!(next, '0' | 'a' | 'b' | 'e' | 'f' | 'n' | 'r' | 't' | 'u' | 'v'));
            word.text.push(next);
            continue;
        }
        if (c.is_control() && !matches!(c, '\t' | '\n' | '\r'))
            || (ps && (matches!(c, '‘' | '’' | '“' | '”') || (!c.is_ascii() && c.is_whitespace())))
        {
            return None;
        }
        if let Some(q) = quote {
            let word = word.as_mut()?;
            match c {
                c if c == q => {
                    if ps && chars.next_if_eq(&q).is_some() {
                        word.text.push(c);
                    } else {
                        quote = None;
                    }
                }
                '$' if q == '"' && !cmd => {
                    if chars.peek() == Some(&'(') {
                        return None;
                    }
                    word.dynamic = true;
                }
                '`' if q == '"' && !cmd => return None,
                '!' if q == '"' && !ps => return None,
                c => word.text.push(c),
            }
            continue;
        }
        match c {
            ' ' | '\t' => tokens.extend(word.take().map(Token::Word)),
            '\'' | '"' if !(cmd && c == '\'') => {
                let word = word.get_or_insert_with(Default::default);
                word.quoted_parts = word.quoted_parts.saturating_add(1);
                quote = Some(c);
            }
            '#' if word.is_none() && !cmd => while chars.next_if(|&c| c != '\n').is_some() {},
            '\n' | '\r' | ';' | '|' | '&' if !(cmd && c == ';') && !(c == '&' && !ps && !cmd && chars.peek() == Some(&'>')) => {
                if c == '\r' && !((ps || cmd) && chars.next_if_eq(&'\n').is_some()) {
                    return None;
                }
                if matches!(c, '&' | '|') {
                    let _ = chars.next_if_eq(&c);
                    if c == '|' && !ps {
                        let _ = chars.next_if_eq(&'&');
                    }
                }
                tokens.extend(word.take().map(Token::Word));
                tokens.push(Token::Boundary);
            }
            '>' | '<' | '&' => {
                if (c == '<' && matches!(chars.peek(), Some('<' | '(' | '#'))) || (c == '>' && chars.peek() == Some(&'(')) {
                    return None;
                }
                let descriptor = |w: &Word| w.text.bytes().all(|b| b.is_ascii_digit()) || ps && w.text == "*";
                tokens.extend(word.take().filter(|w| !descriptor(w)).map(Token::Word));
                if c == '&' {
                    chars.next_if_eq(&'>')?;
                }
                let _ = chars.next_if_eq(&'>');
                let _ = chars.next_if_eq(&'&');
                tokens.push(Token::Redirect);
            }
            // These constructs can contain commands of their own.
            '(' | ')' | '{' | '}' | '`' => return None,
            '!' if !ps => return None,
            '$' | '*' | '?' | '[' | ']' | '~' | '!' => {
                let word = word.get_or_insert_with(Default::default);
                word.dynamic = true;
                word.text.push(c);
            }
            '@' if ps => {
                let word = word.get_or_insert_with(Default::default);
                word.dynamic = true;
                word.text.push(c);
            }
            c => word.get_or_insert_with(Default::default).text.push(c),
        }
    }
    if quote.is_some() {
        return None;
    }
    tokens.extend(word.map(Token::Word));
    Some(tokens)
}
