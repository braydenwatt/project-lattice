use super::{
    auth::Account,
    component,
    profile::{self, Profile},
    Coordinator,
};
use anyhow::{bail, ensure, Context, Result};
use reqwest::blocking::Client;
use serde::Deserialize;
use serde_json::Value;
use sha1::{Digest, Sha1};
use std::{
    collections::HashMap,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Component, Path, PathBuf},
    process::Command,
};

const VERSIONS: &str = "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json";
const ASSETS: &str = "https://resources.download.minecraft.net";
const FABRIC: &str = "https://meta.fabricmc.net/v2/versions/loader";
const MAX_DOWNLOAD: u64 = 512 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Title,
    World(String),
    Server(String),
}

#[derive(Clone, Deserialize)]
struct Download {
    url: String,
    sha1: String,
    size: Option<u64>,
    path: Option<String>,
    id: Option<String>,
}

#[derive(Deserialize)]
struct Manifest {
    versions: Vec<Version>,
}

#[derive(Deserialize)]
struct Version {
    id: String,
    url: String,
    sha1: String,
}

#[derive(Default, Deserialize)]
struct Arguments {
    #[serde(default)]
    game: Vec<Value>,
    #[serde(default)]
    jvm: Vec<Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Metadata {
    id: String,
    #[serde(rename = "type")]
    version_type: String,
    main_class: String,
    arguments: Arguments,
    libraries: Vec<Library>,
    downloads: HashMap<String, Download>,
    asset_index: Download,
    java_version: Java,
    #[serde(default)]
    logging: HashMap<String, Logging>,
}

#[derive(Deserialize)]
struct Java {
    #[serde(rename = "majorVersion")]
    major: u32,
}

#[derive(Deserialize)]
struct Logging {
    argument: String,
    file: Download,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Fabric {
    id: String,
    inherits_from: String,
    main_class: String,
    arguments: Arguments,
    libraries: Vec<Library>,
}

#[derive(Deserialize)]
struct Library {
    name: String,
    url: Option<String>,
    downloads: Option<LibraryDownloads>,
    rules: Option<Vec<Rule>>,
    #[serde(default)]
    natives: HashMap<String, String>,
}

#[derive(Deserialize)]
struct LibraryDownloads {
    artifact: Option<Download>,
    #[serde(default)]
    classifiers: HashMap<String, Download>,
}

#[derive(Deserialize)]
struct Rule {
    action: String,
    #[serde(default)]
    os: HashMap<String, String>,
    #[serde(default)]
    features: HashMap<String, Option<bool>>,
}

#[derive(Deserialize)]
struct Conditional {
    rules: Vec<Rule>,
    value: Value,
}

#[derive(Deserialize)]
struct AssetIndex {
    objects: HashMap<String, Asset>,
    #[serde(default, rename = "virtual")]
    virtual_index: bool,
    #[serde(default)]
    map_to_resources: bool,
}

#[derive(Deserialize)]
struct Asset {
    hash: String,
    size: u64,
}

pub struct Installation {
    java: PathBuf,
    instance: PathBuf,
    assets: PathBuf,
    natives: PathBuf,
    classpath: String,
    metadata: Metadata,
    fabric: Option<Fabric>,
    logging: Option<String>,
}

impl Installation {
    pub fn command(&self, account: &Account, target: &Target) -> Result<(Command, Vec<String>)> {
        let features = |key: &str| match key {
            "has_quick_plays_support" => true,
            "is_quick_play_singleplayer" => matches!(target, Target::World(_)),
            "is_quick_play_multiplayer" => matches!(target, Target::Server(_)),
            _ => false,
        };
        let (version, main) = self
            .fabric
            .as_ref()
            .map_or((&self.metadata.id, &self.metadata.main_class), |f| {
                (&f.id, &f.main_class)
            });
        let mut substitutions = HashMap::from([
            ("launcher_name", "Project Lattice".to_owned()),
            ("launcher_version", "0.6".to_owned()),
            ("classpath", self.classpath.clone()),
            ("classpath_separator", ":".to_owned()),
            (
                "library_directory",
                self.assets
                    .parent()
                    .unwrap()
                    .join("libraries")
                    .to_string_lossy()
                    .into_owned(),
            ),
            (
                "natives_directory",
                self.natives.to_string_lossy().into_owned(),
            ),
            (
                "game_directory",
                self.instance.to_string_lossy().into_owned(),
            ),
            ("assets_root", self.assets.to_string_lossy().into_owned()),
            (
                "assets_index_name",
                self.metadata
                    .asset_index
                    .id
                    .as_ref()
                    .context("Minecraft assets have no index name.")?
                    .to_owned(),
            ),
            ("version_name", version.to_owned()),
            ("version_type", self.metadata.version_type.clone()),
            ("auth_player_name", account.name.clone()),
            ("auth_uuid", account.id.clone()),
            ("auth_access_token", account.token.clone()),
            ("auth_session", account.token.clone()),
            ("auth_xuid", account.xuid.clone()),
            ("clientid", account.client_id.clone()),
            ("user_type", "msa".to_owned()),
            ("user_properties", "{}".to_owned()),
            (
                "quickPlayPath",
                self.instance
                    .join("quickplay/strata.json")
                    .to_string_lossy()
                    .into_owned(),
            ),
        ]);
        match target {
            Target::World(world) => {
                substitutions.insert("quickPlaySingleplayer", world.clone());
            }
            Target::Server(server) => {
                substitutions.insert("quickPlayMultiplayer", server.clone());
            }
            Target::Title => {}
        }
        let expand = |value: &str| -> Result<String> {
            let mut result = String::new();
            let mut rest = value;
            while let Some((before, after)) = rest.split_once("${") {
                result.push_str(before);
                let (key, tail) = after
                    .split_once('}')
                    .context("Invalid Minecraft argument placeholder.")?;
                result.push_str(substitutions.get(key).with_context(|| {
                    format!("Unsupported Minecraft argument placeholder {key}.")
                })?);
                rest = tail;
            }
            result.push_str(rest);
            Ok(result)
        };
        let mut args = vec![
            "-Xms512M".into(),
            if self.fabric.is_some() {
                "-Xmx6G".into()
            } else {
                "-Xmx3G".into()
            },
        ];
        for list in std::iter::once(&self.metadata.arguments.jvm)
            .chain(self.fabric.iter().map(|f| &f.arguments.jvm))
        {
            for arg in arguments(list, &features)? {
                args.push(expand(&arg)?);
            }
        }
        if let Some(logging) = &self.logging {
            args.push(logging.clone());
        }
        args.push(main.to_owned());
        let mut game = Vec::new();
        for list in std::iter::once(&self.metadata.arguments.game)
            .chain(self.fabric.iter().map(|f| &f.arguments.game))
        {
            for arg in arguments(list, &features)? {
                game.push(expand(&arg)?);
            }
        }
        for (expected, description) in [
            ("--quickPlaySingleplayer", "singleplayer"),
            ("--quickPlayMultiplayer", "server"),
        ] {
            let requested = matches!(
                (expected, target),
                ("--quickPlaySingleplayer", Target::World(_))
                    | ("--quickPlayMultiplayer", Target::Server(_))
            );
            ensure!(!requested || game.iter().any(|arg| arg == expected),
                "Minecraft {} does not advertise {description} Quick Play. Use the title screen instead.", self.metadata.id);
        }
        args.extend(game);
        let mut command = Command::new(&self.java);
        command
            .current_dir(&self.instance)
            .env_remove("_JAVA_OPTIONS")
            .env_remove("JAVA_TOOL_OPTIONS")
            .env_remove("JDK_JAVA_OPTIONS");
        Ok((command, args))
    }
}

fn allowed(rules: Option<&[Rule]>, features: &impl Fn(&str) -> bool) -> Result<bool> {
    let Some(rules) = rules else {
        return Ok(true);
    };
    let mut accepted = false;
    for rule in rules {
        let mut matches = true;
        for (key, value) in &rule.os {
            matches &= match key.as_str() {
                "name" => match value.as_str() {
                    "osx" => true,
                    "osx-arm64" => cfg!(target_arch = "aarch64"),
                    _ => false,
                },
                "arch" => match value.as_str() {
                    "arm64" | "aarch64" => cfg!(target_arch = "aarch64"),
                    "x86_64" | "amd64" => cfg!(target_arch = "x86_64"),
                    _ => false,
                },
                "version" => regex::Regex::new(value)?.is_match(os_release()),
                _ => false,
            };
        }
        if matches
            && rule
                .features
                .iter()
                .all(|(key, expected)| expected.is_none_or(|v| features(key) == v))
        {
            accepted = match rule.action.as_str() {
                "allow" => true,
                "disallow" => false,
                _ => bail!("Unknown action in Minecraft metadata."),
            };
        }
    }
    Ok(accepted)
}

fn os_release() -> &'static str {
    static RELEASE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    RELEASE.get_or_init(|| {
        Command::new("/usr/bin/sw_vers")
            .arg("-productVersion")
            .output()
            .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned())
            .unwrap_or_default()
    })
}

fn arguments(values: &[Value], features: &impl Fn(&str) -> bool) -> Result<Vec<String>> {
    let mut output = Vec::new();
    for item in values {
        if let Some(argument) = item.as_str() {
            output.push(argument.to_owned());
        } else {
            let rule: Conditional = serde_json::from_value(item.clone())
                .context("Invalid conditional Minecraft arguments.")?;
            if allowed(Some(&rule.rules), features)? {
                if let Some(arg) = rule.value.as_str() {
                    output.push(arg.to_owned());
                } else {
                    for arg in rule
                        .value
                        .as_array()
                        .context("Invalid Minecraft argument list.")?
                    {
                        output.push(
                            arg.as_str()
                                .context("Invalid Minecraft argument.")?
                                .to_owned(),
                        );
                    }
                }
            }
        }
    }
    Ok(output)
}

pub fn prepare(
    http: &Client,
    root: &Path,
    source_cache: Option<&Path>,
    instance: &Path,
    profile: &Profile,
    job: &Coordinator,
) -> Result<Installation> {
    let cache = root.join("runtime");
    profile::reject_link(&cache)?;
    fs::create_dir_all(&cache)?;
    let store = Store {
        http,
        cache: &cache,
        source: source_cache,
        job,
    };
    let manifest: Manifest = http.get(VERSIONS).send()?.error_for_status()?.json()?;
    let version = manifest
        .versions
        .into_iter()
        .find(|entry| entry.id == profile.version)
        .context("The selected Minecraft version is absent from Mojang’s manifest.")?;
    let version_file = store.file(
        &download(version.url, version.sha1),
        &format!("versions/{0}/{0}.json", profile.version),
        &[],
    )?;
    let metadata: Metadata = serde_json::from_reader(File::open(version_file)?)
        .context("This Minecraft version does not provide the modern metadata V0.6 supports.")?;
    ensure!(
        metadata.id == profile.version,
        "Minecraft metadata version mismatch."
    );
    let fabric = if let Some(loader) = &profile.fabric {
        let url = format!("{FABRIC}/{}/{loader}/profile/json", profile.version);
        let data: Fabric = http.get(url).send()?.error_for_status()?.json()?;
        ensure!(
            data.inherits_from == profile.version,
            "Fabric metadata targets a different Minecraft version."
        );
        Some(data)
    } else {
        None
    };
    let java = select_java(root, source_cache, metadata.java_version.major, job)?;
    let natives = store.path(&format!("natives/{}/jni", profile.version))?;
    fs::create_dir_all(&natives)?;
    let mut classpath = Vec::new();
    let mut selected = std::collections::HashSet::new();
    for lib in fabric
        .iter()
        .flat_map(|f| f.libraries.iter())
        .chain(&metadata.libraries)
    {
        job.check()?;
        if !allowed(lib.rules.as_deref(), &|_| false)? {
            continue;
        }
        let tokens: Vec<_> = lib.name.split(':').collect();
        let [group, artifact, _, ..] = tokens.as_slice() else {
            bail!("Invalid Minecraft library coordinate.");
        };
        let key = (
            group.to_owned(),
            artifact.to_owned(),
            tokens.get(3).copied().unwrap_or("").to_owned(),
        );
        if !selected.insert(key) {
            continue;
        }
        if let Some(downloads) = &lib.downloads {
            if let Some(download) = &downloads.artifact {
                let relative = format!(
                    "libraries/{}",
                    download
                        .path
                        .as_deref()
                        .context("Missing Minecraft library path.")?
                );
                classpath.push(store.file(download, &relative, &[relative.as_str()])?);
            }
            if let Some(classifier) = lib.natives.get("osx") {
                let arch = if cfg!(target_pointer_width = "64") {
                    "64"
                } else {
                    "32"
                };
                let name = classifier.replace("${arch}", arch);
                let native = downloads
                    .classifiers
                    .get(&name)
                    .context("Missing macOS native library in Minecraft metadata.")?;
                let relative = format!(
                    "libraries/{}",
                    native
                        .path
                        .as_deref()
                        .context("Missing native archive path.")?
                );
                let archive = store.file(native, &relative, &[relative.as_str()])?;
                extract_natives(&archive, &natives, job)?;
            }
        } else {
            let relative = maven_path(&lib.name)?;
            let repository = lib
                .url
                .as_deref()
                .context("Missing Fabric Maven repository.")?;
            ensure!(
                repository == "https://maven.fabricmc.net/",
                "Unexpected Fabric repository."
            );
            let url = format!("{repository}{relative}");
            let checksum = http
                .get(format!("{url}.sha1"))
                .send()?
                .error_for_status()?
                .text()?;
            let checksum = checksum
                .split_whitespace()
                .next()
                .context("Missing Fabric library checksum.")?
                .to_owned();
            let relative = format!("libraries/{relative}");
            classpath.push(store.file(
                &download(url, checksum),
                &relative,
                &[relative.as_str()],
            )?);
        }
    }
    let base = metadata
        .downloads
        .get("client")
        .context("No client download in Minecraft metadata.")?;
    let vanilla = format!("versions/{0}/{0}.jar", profile.version);
    let old = profile.fabric.as_ref().map(|loader| {
        let id = format!("{}-{loader}", profile.version);
        format!("versions/{id}/{id}.jar")
    });
    let mut candidates = vec![vanilla.as_str()];
    let pending = old.as_deref().unwrap_or("");
    if !pending.is_empty() {
        candidates.push(pending);
    }
    // Modrinth stores the installed Fabric client JAR under a combined ID.
    if old.is_none() && profile.version == "26.3" {
        candidates.push("versions/26.3-0.20.1/26.3-0.20.1.jar");
    }
    classpath.push(store.file(base, &vanilla, &candidates)?);
    let index = metadata
        .asset_index
        .id
        .as_deref()
        .context("No asset index ID.")?;
    component(index)?;
    let index_path = format!("assets/indexes/{index}.json");
    let index: AssetIndex = serde_json::from_reader(File::open(store.file(
        &metadata.asset_index,
        &index_path,
        &[&index_path],
    )?)?)?;
    ensure!(
        !index.virtual_index && !index.map_to_resources,
        "This legacy Minecraft assets layout is unsupported."
    );
    let mut verified_assets = std::collections::HashSet::new();
    for asset in index.objects.values() {
        job.check()?;
        hash_ok(&asset.hash)?;
        if !verified_assets.insert(&asset.hash) {
            continue;
        }
        let object = format!("{}/{}", &asset.hash[..2], asset.hash);
        let relative = format!("assets/objects/{object}");
        store.file(
            &Download {
                url: format!("{ASSETS}/{object}"),
                sha1: asset.hash.clone(),
                size: Some(asset.size),
                path: None,
                id: None,
            },
            &relative,
            &[&relative],
        )?;
    }
    let logging = metadata
        .logging
        .get("client")
        .map(|logging| -> Result<String> {
            let id = logging
                .file
                .id
                .as_deref()
                .context("Missing Minecraft log profile name.")?;
            component(id)?;
            let path = format!("log_configs/{id}");
            let file = store.file(&logging.file, &path, &[&path])?;
            Ok(logging.argument.replace("${path}", &file.to_string_lossy()))
        })
        .transpose()?;
    let classpath = classpath
        .iter()
        .map(|path| path.to_string_lossy())
        .collect::<Vec<_>>()
        .join(":");
    Ok(Installation {
        java,
        instance: instance.to_owned(),
        assets: cache.join("assets"),
        natives,
        classpath,
        metadata,
        fabric,
        logging,
    })
}

fn maven_path(value: &str) -> Result<String> {
    let parts: Vec<_> = value.split(':').collect();
    let [group, artifact, version] = parts.as_slice() else {
        bail!("Unsupported Fabric Maven coordinate.");
    };
    for part in group.split('.').chain([*artifact, *version]) {
        component(part)?;
    }
    Ok(format!(
        "{group}/{artifact}/{version}/{artifact}-{version}.jar",
        group = group.replace('.', "/")
    ))
}

fn download(url: String, sha1: String) -> Download {
    Download {
        url,
        sha1,
        size: None,
        path: None,
        id: None,
    }
}

struct Store<'a> {
    http: &'a Client,
    cache: &'a Path,
    source: Option<&'a Path>,
    job: &'a Coordinator,
}

impl Store<'_> {
    fn path(&self, relative: &str) -> Result<PathBuf> {
        let mut path = self.cache.to_owned();
        for part in Path::new(relative).components() {
            let Component::Normal(name) = part else {
                bail!("An installed Minecraft path escaped the cache.");
            };
            ensure!(
                !name.to_string_lossy().contains(':'),
                "Invalid Minecraft cache path."
            );
            path.push(name);
            profile::reject_link(&path)?;
        }
        Ok(path)
    }

    fn file(&self, data: &Download, relative: &str, candidates: &[&str]) -> Result<PathBuf> {
        self.job.check()?;
        hash_ok(&data.sha1)?;
        let url = reqwest::Url::parse(&data.url)?;
        ensure!(
            url.scheme() == "https"
                && matches!(
                    url.host_str(),
                    Some(
                        "piston-meta.mojang.com"
                            | "piston-data.mojang.com"
                            | "libraries.minecraft.net"
                            | "resources.download.minecraft.net"
                            | "maven.fabricmc.net"
                            | "launchermeta.mojang.com"
                    )
                ),
            "Minecraft metadata points outside the official download hosts."
        );
        let path = self.path(relative)?;
        if checked(&path, data)? {
            return Ok(path);
        }
        let parent = path
            .parent()
            .context("Missing Minecraft cache directory.")?;
        fs::create_dir_all(parent)?;
        let temporary = parent.join(format!(".strata-download-{}", uuid::Uuid::new_v4()));
        let operation = (|| -> Result<()> {
            if let Some(source) = self.source {
                for candidate in candidates {
                    let existing = source.join(candidate);
                    if checked(&existing, data)? {
                        fs::copy(&existing, &temporary)?;
                        ensure!(
                            checked(&temporary, data)?,
                            "The import source changed while reading {relative}."
                        );
                        fs::rename(&temporary, &path)?;
                        return Ok(());
                    }
                }
            }
            let cap = data.size.unwrap_or(MAX_DOWNLOAD);
            ensure!(
                cap <= MAX_DOWNLOAD,
                "Minecraft file exceeds the installer limit."
            );
            let mut input = self.http.get(url).send()?.error_for_status()?.take(cap + 1);
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&temporary)?;
            let mut buffer = [0u8; 65536];
            loop {
                self.job.check()?;
                let n = input.read(&mut buffer)?;
                if n == 0 {
                    break;
                }
                file.write_all(&buffer[..n])?;
            }
            ensure!(
                file.metadata()?.len() <= cap && checked(&temporary, data)?,
                "Checksum or size mismatch for {relative}."
            );
            fs::rename(&temporary, &path)?;
            Ok(())
        })();
        if operation.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        operation.with_context(|| format!("Installing {relative}"))?;
        Ok(path)
    }
}

fn hash_ok(value: &str) -> Result<()> {
    ensure!(
        value.len() == 40 && value.bytes().all(|b| b.is_ascii_hexdigit()),
        "Invalid Minecraft SHA-1."
    );
    Ok(())
}

fn checked(path: &Path, data: &Download) -> Result<bool> {
    let mut file = match File::open(path) {
        Ok(file) => file,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(err) => return Err(err.into()),
    };
    let info = file.metadata()?;
    if !info.is_file()
        || data.size.is_some_and(|size| info.len() != size)
        || info.len() > MAX_DOWNLOAD
    {
        return Ok(false);
    }
    let mut sha = Sha1::new();
    io::copy(&mut file, &mut sha)?;
    Ok(format!("{:x}", sha.finalize()).eq_ignore_ascii_case(&data.sha1))
}

fn extract_natives(archive: &Path, directory: &Path, job: &Coordinator) -> Result<()> {
    let mut zip = zip::ZipArchive::new(File::open(archive)?)?;
    for index in 0..zip.len() {
        job.check()?;
        let mut entry = zip.by_index(index)?;
        let Some(path) = entry.enclosed_name() else {
            bail!("Unsafe path in downloaded Minecraft native JAR.");
        };
        if !matches!(
            path.extension().and_then(|s| s.to_str()),
            Some("dylib" | "jnilib" | "so")
        ) {
            continue;
        }
        let path = directory.join(path.file_name().context("Missing native library name.")?);
        profile::reject_link(&path)?;
        let size = entry.size();
        ensure!(
            size <= MAX_DOWNLOAD,
            "A Minecraft native library exceeds the installer limit."
        );
        let n = io::copy(&mut entry.by_ref().take(size + 1), &mut File::create(path)?)?;
        ensure!(n == size, "A Minecraft native library is truncated.");
    }
    Ok(())
}

fn select_java(
    root: &Path,
    source: Option<&Path>,
    major: u32,
    job: &Coordinator,
) -> Result<PathBuf> {
    let is_java = |path: &Path| {
        let Ok(output) = Command::new(path)
            .args(["-XshowSettings:properties", "-version"])
            .env_remove("_JAVA_OPTIONS")
            .env_remove("JAVA_TOOL_OPTIONS")
            .env_remove("JDK_JAVA_OPTIONS")
            .output()
        else {
            return false;
        };
        let properties = String::from_utf8_lossy(&output.stderr);
        let arch = if cfg!(target_arch = "aarch64") {
            "aarch64"
        } else {
            "x86_64"
        };
        output.status.success()
            && properties
                .lines()
                .any(|l| l.trim() == format!("java.specification.version = {major}"))
            && properties
                .lines()
                .any(|l| l.trim() == format!("os.arch = {arch}"))
    };
    if let Some(java) = std::env::var_os("STRATA_JAVA") {
        let java = PathBuf::from(java).canonicalize()?;
        ensure!(
            is_java(&java),
            "STRATA_JAVA must point to native-architecture Java {major}."
        );
        return Ok(java);
    }
    let java_dir = root.join("java");
    profile::reject_link(&java_dir)?;
    let managed = java_dir.join(format!("{major}"));
    profile::reject_link(&managed)?;
    let java = managed.join("bin/java");
    if is_java(&java) {
        return Ok(java);
    }
    if let Ok(output) = Command::new("/usr/libexec/java_home")
        .args(["-F", "-v", &major.to_string()])
        .output()
    {
        if output.status.success() {
            let java =
                PathBuf::from(String::from_utf8_lossy(&output.stdout).trim()).join("bin/java");
            if is_java(&java) {
                return Ok(java);
            }
        }
    }
    if let Some(source) = source {
        if let Ok(runtimes) = fs::read_dir(source.join("java_versions")) {
            for runtime in runtimes {
                job.check()?;
                let home = runtime?.path().join("Contents/Home");
                if !home
                    .canonicalize()
                    .is_ok_and(|path| path.starts_with(source))
                    || !is_java(&home.join("bin/java"))
                {
                    continue;
                }
                ensure!(
                    !managed.exists(),
                    "An existing Project Lattice Java runtime needs repair."
                );
                fs::create_dir_all(&java_dir)?;
                let temp = java_dir.join(format!(".java-{}", uuid::Uuid::new_v4()));
                let imported = copy_java(&home, &temp, &home, job).and_then(|_| {
                    ensure!(
                        is_java(&temp.join("bin/java")),
                        "The copied Java runtime did not validate."
                    );
                    fs::rename(&temp, &managed)?;
                    Ok(())
                });
                if imported.is_err() {
                    let _ = fs::remove_dir_all(&temp);
                }
                imported?;
                return Ok(java);
            }
        }
    }
    bail!(
        "Install a native-architecture Java {major} runtime, or set STRATA_JAVA to its executable."
    )
}

fn copy_java(from: &Path, to: &Path, base: &Path, job: &Coordinator) -> Result<()> {
    job.check()?;
    let meta = fs::symlink_metadata(from)?;
    if meta.is_symlink() {
        let target = fs::read_link(from)?;
        ensure!(
            target.is_relative() && from.canonicalize()?.starts_with(base),
            "Java runtime link points outside the import."
        );
        std::os::unix::fs::symlink(target, to)?;
    } else if meta.is_dir() {
        fs::create_dir(to)?;
        for entry in fs::read_dir(from)? {
            let entry = entry?;
            copy_java(&entry.path(), &to.join(entry.file_name()), base, job)?;
        }
    } else if meta.is_file() {
        fs::copy(from, to)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn matches_macos_rules_and_nullable_quick_play_flags() {
        let values: Vec<Value> = serde_json::from_str(r#"["--gameDir", {"rules":[{"action":"allow","os":{"name":"windows"}}],"value":"skip"},{"rules":[{"action":"allow","features":{"is_quick_play_singleplayer":true,"is_quick_play_realms":null}}],"value":["--quickPlaySingleplayer","${quickPlaySingleplayer}"]}]"#).unwrap();
        assert_eq!(
            arguments(&values, &|key| key == "is_quick_play_singleplayer").unwrap(),
            [
                "--gameDir",
                "--quickPlaySingleplayer",
                "${quickPlaySingleplayer}"
            ]
        );
    }
}
