//! # JWT Secret Key Generation Task
//!
//! Provides the `cargo loco task jwt:secret` CLI task for generating a CSPRNG 256-bit JWT secret
//! and writing it to `.env` with `0600` permissions on Unix.

use std::{fs, io::ErrorKind, path::Path};

use loco_rs::prelude::*;
use rand::RngExt;

/// Generates a 64-hex-char CSPRNG JWT secret (256-bit entropy) and persists it to `env_path`.
pub fn generate_and_persist_jwt_secret_at(env_path: &Path) -> Result<String> {
    let mut bytes = [0u8; 32];
    rand::rng().fill(&mut bytes);
    let new_secret = hex::encode(bytes);

    tracing::info!(secret_len = new_secret.len(), "Generated a CSPRNG JWT_SECRET key");

    let content = match fs::read_to_string(env_path) {
        Ok(c) => c,
        Err(e) if e.kind() == ErrorKind::NotFound => String::new(),
        Err(e) => {
            return Err(Error::string(&format!(
                "Failed to read env file '{}': {e}",
                env_path.display()
            )));
        }
    };

    let mut found = false;
    let mut updated_lines = Vec::new();
    for line in content.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("JWT_SECRET=") || trimmed.starts_with("export JWT_SECRET=") {
            let prefix = if trimmed.starts_with("export ") {
                "export JWT_SECRET="
            } else {
                "JWT_SECRET="
            };
            updated_lines.push(format!("{prefix}{new_secret}"));
            found = true;
        } else {
            updated_lines.push(line.to_string());
        }
    }

    if !found {
        updated_lines.push(format!("JWT_SECRET={new_secret}"));
    }

    let mut updated_content = updated_lines.join("\n");
    if !updated_content.ends_with('\n') {
        updated_content.push('\n');
    }

    fs::write(env_path, &updated_content).map_err(|e| {
        tracing::error!(error = %e, path = %env_path.display(), "Failed to write env file");
        Error::string(&format!("Failed to write env file '{}': {e}", env_path.display()))
    })?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Err(err) = fs::set_permissions(env_path, fs::Permissions::from_mode(0o600)) {
            tracing::warn!(error = %err, path = %env_path.display(), "Failed to set 0600 permissions on env file");
        }
    }

    tracing::info!(path = %env_path.display(), "Successfully synced JWT_SECRET");
    Ok(new_secret)
}

/// JWT Secret generation and update task
pub struct JwtSecret;

#[async_trait]
impl Task for JwtSecret {
    fn task(&self) -> TaskInfo {
        TaskInfo {
            name: "jwt:secret".to_string(),
            detail: "Generate a strong cryptographic JWT_SECRET key and auto-update the .env file".to_string(),
        }
    }

    async fn run(&self, _app_context: &AppContext, vars: &task::Vars) -> Result<()> {
        let env_path = vars
            .cli_arg("path")
            .ok()
            .map_or_else(|| Path::new(".env").to_path_buf(), std::path::PathBuf::from);
        generate_and_persist_jwt_secret_at(&env_path).map(|_| ())
    }
}
