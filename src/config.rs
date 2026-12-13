//! One embedded, component-owned flags2env schema per executable.
//! Do not read a workspace-controlled CLI schema or mutate process environment.
use flags2env::BundledFlags2Env;
use std::{collections::HashMap, ffi::OsString, io::Write};

pub type Error = Box<dyn std::error::Error + Send + Sync>;
pub struct Config(HashMap<String, String>);

impl Config {
    pub fn load(command: &str, schema: &str, allowed: &[&str]) -> Result<Option<Self>, Error> {
        let mut tmp = tempfile::NamedTempFile::new()?;
        tmp.write_all(schema.as_bytes())?;
        tmp.flush()?;
        let path = tmp.path().to_str().ok_or("configuration path is not UTF-8")?;
        let argv = std::env::args_os().map(|s| s.into_string().map_err(|_| "arguments must be UTF-8")).collect::<Result<Vec<_>,_>>()?;
        let parser = BundledFlags2Env::new();
        parser.audit_config(Some(path)).map_err(|_| "invalid embedded CLI schema")?;
        if parser.is_help_requested(&argv).map_err(|_| "cannot parse help")? {
            let help = parser.help_table_for_argv(command, &argv, 0, Some(path)).map_err(|_| "cannot render help")?;
            print!("{help}");
            return Ok(None);
        }
        let parsed = parser.parse_structured(&argv, Some(path)).map_err(|_| "invalid arguments")?;
        if !parsed.errors.is_empty() || !parsed.unknown_options.is_empty() || !parsed.extras.is_empty() {
            return Err("unexpected arguments".into());
        }
        let mut values = HashMap::new();
        for key in allowed {
            if let Some(value) = std::env::var_os(key) {
                values.insert((*key).to_owned(), value.into_string().map_err(|_| "configuration must be UTF-8")?);
            }
            if let Some(value) = parsed.provided_flags.get(*key) {
                values.insert((*key).to_owned(), value.clone());
            }
        }
        Ok(Some(Self(values)))
    }

    pub fn get(&self, key: &str) -> Option<OsString> {
        self.0.get(key).map(OsString::from)
    }
    pub fn required(&self, key: &str) -> Result<String, Error> {
        self.0.get(key).cloned().ok_or_else(|| format!("missing configuration: {key}").into())
    }
}
