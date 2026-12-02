use std::fmt;

/// An error the user caused and can fix, such as deleting the default workspace. The TUI shows
/// these in its panel; any other error exits.
#[derive(Debug)]
pub struct UserError(pub String);

impl fmt::Display for UserError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for UserError {}
