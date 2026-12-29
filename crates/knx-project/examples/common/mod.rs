use std::io::Write;

use knx_project::{Error, ProjectFile};

/// Opens a project and asks for the password if it has one.
///
/// It is not taken from the command line, where it would stay in the history.
pub fn open(path: &str) -> Result<ProjectFile, Box<dyn std::error::Error>> {
    match ProjectFile::open(path) {
        Err(Error::PasswordProtected) => {
            eprint!("Project password (visible while typing): ");
            std::io::stderr().flush()?;
            let mut password = String::new();
            std::io::stdin().read_line(&mut password)?;
            let password = password.trim_end_matches(['\r', '\n']);
            Ok(ProjectFile::open_with_password(path, password)?)
        }
        result => Ok(result?),
    }
}
