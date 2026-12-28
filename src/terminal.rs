use crate::{airports::AirportDb, Result};
use rustyline::{
    completion::{Completer, Pair}, CompletionType, Config,
    error::ReadlineError, highlight::Highlighter, hint::Hinter,
    history::DefaultHistory, validate::Validator, Context, Editor, Helper,
};
use std::io::{self, IsTerminal, Write};

struct AirportHelper<'a> {
    db: &'a AirportDb,
    airport_mode: bool,
}
impl Helper for AirportHelper<'_> {}
impl Highlighter for AirportHelper<'_> {}
impl Validator for AirportHelper<'_> {}
impl Hinter for AirportHelper<'_> { type Hint = String; }

impl Completer for AirportHelper<'_> {
    type Candidate = Pair;
    fn complete(&self, line: &str, pos: usize, _: &Context<'_>) -> rustyline::Result<(usize, Vec<Pair>)> {
        if !self.airport_mode || pos != line.len() {
            return Ok((pos, Vec::new()));
        }
        let pairs = self.db.best(line).into_iter().take(30).map(|airport| Pair {
            display: airport.label(),
            replacement: airport.code.clone(),
        }).collect();
        Ok((0, pairs))
    }
}

pub struct Terminal<'a> {
    editor: Option<Editor<AirportHelper<'a>, DefaultHistory>>,
}

impl<'a> Terminal<'a> {
    pub fn new(db: &'a AirportDb, plain: bool) -> Result<Self> {
        let editor = if !plain && io::stdin().is_terminal() && io::stdout().is_terminal() {
            let config = Config::builder().completion_type(CompletionType::List)
                .auto_add_history(true).build();
            let mut editor = Editor::with_config(config)?;
            editor.set_helper(Some(AirportHelper { db, airport_mode: false }));
            Some(editor)
        } else {
            None
        };
        Ok(Self { editor })
    }

    pub fn prompt(&mut self, label: &str, default: Option<&str>, airport_mode: bool) -> Result<String> {
        let prompt = match default {
            Some("") | None => format!("{label}: "),
            Some(value) => format!("{label} [{value}]: "),
        };
        loop {
            let line = if let Some(editor) = &mut self.editor {
                if let Some(helper) = editor.helper_mut() {
                    helper.airport_mode = airport_mode;
                }
                match editor.readline(&prompt) {
                    Ok(line) => line,
                    Err(ReadlineError::Interrupted) => return Err("cancelled".into()),
                    Err(ReadlineError::Eof) => return Err("end of input".into()),
                    Err(error) => return Err(error.into()),
                }
            } else {
                eprint!("{prompt}");
                io::stderr().flush()?;
                let mut input = String::new();
                if io::stdin().read_line(&mut input)? == 0 { return Err("end of input".into()); }
                input
            };
            let input = line.trim();
            if !input.is_empty() { return Ok(input.into()); }
            if let Some(default) = default { return Ok(default.into()); }
            eprintln!("A value is required.");
        }
    }

    pub fn validated<T>(
        &mut self, label: &str, default: Option<&str>, airport_mode: bool,
        validate: impl Fn(&str) -> std::result::Result<T, String>,
    ) -> Result<T> {
        loop {
            match validate(&self.prompt(label, default, airport_mode)?) {
                Ok(value) => return Ok(value),
                Err(message) => eprintln!("{message}"),
            }
        }
    }
}
