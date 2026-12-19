//! A small argument parser: `--name value`, `--flag` and positionals.

pub struct Args {
    items: Vec<Option<String>>,
}

impl Args {
    pub fn new(items: Vec<String>) -> Args {
        Args { items: items.into_iter().map(Some).collect() }
    }

    /// Take `--name VALUE` if present.
    pub fn value(&mut self, name: &str) -> Result<Option<String>, String> {
        for i in 0..self.items.len() {
            if self.items[i].as_deref() == Some(name) {
                self.items[i] = None;
                return match self.items.get_mut(i + 1).and_then(|v| v.take()) {
                    Some(v) => Ok(Some(v)),
                    None => Err(format!("{name} needs a value")),
                };
            }
        }
        Ok(None)
    }

    pub fn parse<T: std::str::FromStr>(&mut self, name: &str) -> Result<Option<T>, String> {
        match self.value(name)? {
            Some(v) => v.parse::<T>().map(Some).map_err(|_| format!("{name}: '{v}' is not a valid value")),
            None => Ok(None),
        }
    }

    pub fn flag(&mut self, name: &str) -> bool {
        for i in 0..self.items.len() {
            if self.items[i].as_deref() == Some(name) {
                self.items[i] = None;
                return true;
            }
        }
        false
    }

    /// Take everything left that does not start with `--`.
    pub fn positionals(&mut self) -> Vec<String> {
        let mut out = Vec::new();
        for it in self.items.iter_mut() {
            if it.as_deref().map(|s| !s.starts_with("--")).unwrap_or(false) {
                out.push(it.take().unwrap());
            }
        }
        out
    }

    /// Fail on anything that was not consumed.
    pub fn finish(&self) -> Result<(), String> {
        match self.items.iter().flatten().next() {
            Some(x) => Err(format!("unexpected argument '{x}'. Run 'pnest help'.")),
            None => Ok(()),
        }
    }
}
