//! C-38 : lecture de la ligne de commande. Maturite : `STABLE`.

use crate::CliError;

/// Arguments d'une commande : positionnels, puis options `--nom valeur`.
#[derive(Debug, Default)]
pub struct Args<'a> {
    /// Arguments sans nom, dans l'ordre.
    pub positional: Vec<&'a str>,
    options: Vec<(&'a str, &'a str)>,
}

impl<'a> Args<'a> {
    /// Lit les arguments. Une option hors de `known`, repetee ou sans valeur est une
    /// erreur : une faute de frappe ne doit pas etre ignoree en silence.
    ///
    /// # Errors
    ///
    /// [`CliError::Usage`] sur une option invalide ou un mauvais nombre d'arguments.
    pub fn parse(
        arguments: &'a [String],
        positional: usize,
        known: &[&str],
    ) -> Result<Self, CliError> {
        let mut args = Self::default();
        let mut iter = arguments.iter().map(String::as_str);
        while let Some(argument) = iter.next() {
            let Some(name) = argument.strip_prefix("--") else {
                args.positional.push(argument);
                continue;
            };
            if !known.contains(&name) {
                return Err(CliError::Usage(format!("option inconnue : --{name}")));
            }
            if args.option(name).is_some() {
                return Err(CliError::Usage(format!("option repetee : --{name}")));
            }
            let value = iter
                .next()
                .ok_or_else(|| CliError::Usage(format!("--{name} attend une valeur")))?;
            args.options.push((name, value));
        }
        if args.positional.len() != positional {
            return Err(CliError::Usage(format!(
                "{positional} argument(s) attendu(s), {} recu(s)",
                args.positional.len()
            )));
        }
        Ok(args)
    }

    /// Valeur d'une option, si elle est donnee.
    #[must_use]
    pub fn option(&self, name: &str) -> Option<&'a str> {
        self.options
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, v)| *v)
    }

    /// Valeur entiere strictement positive d'une option.
    ///
    /// # Errors
    ///
    /// [`CliError::Usage`] si la valeur n'en est pas une.
    pub fn positive(&self, name: &str) -> Result<Option<usize>, CliError> {
        self.option(name)
            .map(|v| {
                v.parse::<usize>().ok().filter(|n| *n > 0).ok_or_else(|| {
                    CliError::Usage(format!("--{name} attend un entier positif : {v}"))
                })
            })
            .transpose()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_owned).collect()
    }

    #[test]
    fn options_and_positionals_are_separated() {
        let line = words("a.db --top 3 7f");
        let args = Args::parse(&line, 2, &["top"]).unwrap();
        assert_eq!(args.positional, ["a.db", "7f"]);
        assert_eq!(args.positive("top").unwrap(), Some(3));
        assert_eq!(args.option("owner"), None);
    }

    #[test]
    fn mistakes_are_refused() {
        for line in ["a.db --tpo 3", "a.db --top", "a.db --top 1 --top 2", "a b"] {
            assert!(Args::parse(&words(line), 1, &["top"]).is_err(), "{line}");
        }
        for line in ["a --top 0", "a --top x"] {
            let line = words(line);
            let args = Args::parse(&line, 1, &["top"]).unwrap();
            assert!(args.positive("top").is_err());
        }
    }
}
