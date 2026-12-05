use super::{component, Coordinator};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Profile {
    pub version: String,
    pub fabric: Option<String>,
    pub world: Option<String>,
}

pub fn open(root: &Path, modrinth: &Path, job: &Coordinator) -> Result<(Profile, PathBuf)> {
    let instances = root.join("instances");
    reject_link(&instances)?;
    if let Ok(version) = std::env::var("STRATA_VANILLA_VERSION") {
        component(&version)?;
        let folder = instances.join(format!("vanilla-{version}"));
        reject_link(&folder)?;
        fs::create_dir_all(&folder)?;
        return Ok((
            Profile {
                version,
                fabric: None,
                world: None,
            },
            folder,
        ));
    }

    let folder = instances.join("forever-world");
    reject_link(&folder)?;
    let descriptor = folder.join(".strata-profile.json");
    if descriptor.is_file() {
        reject_link(&descriptor)?;
        let profile: Profile = serde_json::from_reader(fs::File::open(descriptor)?)?;
        validate(&profile)?;
        return Ok((profile, folder));
    }
    ensure!(
        !folder.exists(),
        "The Project Lattice Forever World folder exists without import metadata."
    );
    let source = modrinth
        .canonicalize()
        .context("Modrinth’s local profile data was not found for import.")?;
    ensure!(
        !root.starts_with(&source) && !source.starts_with(root),
        "Project Lattice storage must be separate from the import source."
    );
    let name = std::env::var("STRATA_MODRINTH_PROFILE").unwrap_or_else(|_| "minecraf (1)".into());
    let world =
        std::env::var("STRATA_MODRINTH_WORLD").unwrap_or_else(|_| "Forever (_) World".into());
    component(&name)?;
    component(&world)?;
    let original = source.join("profiles").join(&name);
    let save = original.join("saves").join(&world);
    ensure!(
        original.canonicalize()? == original
            && save.canonicalize()? == save
            && save.join("level.dat").is_file(),
        "The selected save is missing or redirects outside the profile."
    );
    let lock = save.join("session.lock");
    if lock.is_file() {
        ensure!(
            !Command::new("/usr/sbin/lsof")
                .arg("-t")
                .arg(&lock)
                .output()?
                .status
                .success(),
            "Close the original Minecraft world before importing it."
        );
    }
    let mut uri = String::from("file:");
    for byte in source.join("app.db").to_string_lossy().bytes() {
        if byte.is_ascii_alphanumeric() || b"/-._~".contains(&byte) {
            uri.push(char::from(byte));
        } else {
            uri.push_str(&format!("%{byte:02X}"));
        }
    }
    uri.push_str("?mode=ro&immutable=1");
    let query = format!(
        "SELECT c.game_version,c.loader,coalesce(c.loader_version,'') 
         FROM instances i JOIN instance_content_sets c ON i.applied_content_set_id=c.id
         WHERE i.path='{}' AND i.install_stage='installed'",
        name.replace('\'', "''")
    );
    let result = Command::new("/usr/bin/sqlite3")
        .args(["-readonly", "-batch", "-separator", "\t", &uri, &query])
        .output()?;
    ensure!(
        result.status.success(),
        "The installed Modrinth profile metadata could not be read."
    );
    let row = String::from_utf8(result.stdout)?;
    let fields: Vec<_> = row.trim_end_matches(['\n', '\r']).split('\t').collect();
    let [version, loader, loader_version] = fields.as_slice() else {
        anyhow::bail!("The installed Modrinth profile was not found.");
    };
    let fabric = match *loader {
        "fabric" => Some(loader_version.to_string()),
        "vanilla" => None,
        _ => anyhow::bail!("Project Lattice can import vanilla and Fabric installations."),
    };
    let profile = Profile {
        version: version.to_string(),
        fabric,
        world: Some(world.clone()),
    };
    validate(&profile)?;

    fs::create_dir_all(&instances)?;
    let staging = instances.join(format!(".import-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&staging)?;
    let imported = (|| -> Result<()> {
        for entry in [
            "mods",
            "config",
            "defaultconfigs",
            "resourcepacks",
            "shaderpacks",
            "data",
            "datapacks",
            "options.txt",
            "xaero",
            "schematics",
            "audioplayer_uploads",
            "trueadaptivemusicpacks",
        ] {
            copy(&original.join(entry), &staging.join(entry), job)?;
        }
        let save_target = staging.join("saves").join(&world);
        copy(&save, &save_target, job)?;
        fs::write(
            staging.join(".strata-profile.json"),
            serde_json::to_vec_pretty(&profile)?,
        )?;
        job.check()?;
        fs::rename(&staging, &folder)?;
        Ok(())
    })();
    if imported.is_err() {
        let _ = fs::remove_dir_all(staging);
    }
    imported?;
    Ok((profile, folder))
}

fn validate(profile: &Profile) -> Result<()> {
    component(&profile.version)?;
    if let Some(loader) = &profile.fabric {
        component(loader)?;
    }
    if let Some(world) = &profile.world {
        ensure!(
            Path::new(world).file_name().and_then(|n| n.to_str()) == Some(world),
            "The save must be one directory name."
        );
    }
    Ok(())
}

pub fn reject_link(path: &Path) -> Result<()> {
    ensure!(
        !fs::symlink_metadata(path).is_ok_and(|m| m.is_symlink()),
        "A Project Lattice storage path points outside its directory."
    );
    Ok(())
}

fn copy(from: &Path, to: &Path, job: &Coordinator) -> Result<()> {
    job.check()?;
    let meta = match fs::symlink_metadata(from) {
        Ok(meta) => meta,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    // Import files into a private, newly created directory. Do not import
    // shortcuts that could let Minecraft write back into the source instance.
    ensure!(
        !meta.is_symlink(),
        "The copied profile contains a symbolic link at {}.",
        from.display()
    );
    if meta.is_dir() {
        fs::create_dir_all(to)?;
        for entry in fs::read_dir(from)? {
            let entry = entry?;
            if entry.file_name() != "session.lock" {
                copy(&entry.path(), &to.join(entry.file_name()), job)?;
            }
        }
    } else if meta.is_file() {
        fs::create_dir_all(to.parent().context("Missing import parent")?)?;
        fs::copy(from, to)?;
    }
    Ok(())
}
