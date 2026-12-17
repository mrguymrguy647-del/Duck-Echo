//! Project grants and private publication. No client supplies a file name.
use super::*;
const MAX_PROFILES: usize = 256;
#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Grant {
    pub project: String,
    pub purpose: Purpose,
    pub agent: bool,
}
pub(super) struct Enrollment {
    pub name: String,
    pub permission: Permission,
    pub grant: Grant,
    pub exact_transcript: Option<String>,
}
#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Profile {
    version: u8,
    pub pin: Pin,
    name: String,
    permission: Permission,
    grants: Vec<Grant>,
    created_utc: u64,
    pub sha256: String,
    pub rate: u32,
    frames: u32,
    pub exact_transcript: Option<String>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    profile: Profile,
    digest: String,
}

impl Profile {
    fn bytes(&self) -> Result<Vec<u8>> {
        serde_json::to_vec(self).map_err(|_| integrity())
    }
    fn summary(&self, project: &str, local: bool) -> Option<Value> {
        let allowed: Vec<_> = self
            .grants
            .iter()
            .filter(|g| g.project == project && (local || g.agent))
            .collect();
        if allowed.is_empty() && !local {
            return None;
        }
        let mut v = json!({"pin":self.pin,"name":self.name,"scope":"private_local",
            "uses":allowed.iter().map(|g|g.purpose).collect::<Vec<_>>(),
            "duration_ms":u64::from(self.frames)*1000/u64::from(self.rate),
            "transcript_available":self.exact_transcript.is_some()});
        if local {
            v["agent_uses"] = json!(allowed
                .iter()
                .filter(|g| g.agent)
                .map(|g| g.purpose)
                .collect::<Vec<_>>());
            v["grant_count"] = self.grants.len().into();
            v["permission"] = json!(self.permission);
        }
        Some(v)
    }
}
pub(super) struct Store<'a>(pub &'a Path);

fn sync(dir: &Path) -> Result<()> {
    #[cfg(unix)]
    File::open(dir)
        .and_then(|d| d.sync_all())
        .map_err(io_error)?;
    #[cfg(not(unix))]
    let _ = dir;
    Ok(())
}
fn disabled(p: &Path) -> bool {
    !matches!(p.join("revoked").symlink_metadata(),Err(e) if e.kind()==std::io::ErrorKind::NotFound)
}
impl Store<'_> {
    // Keep the inode. The OS releases the lock on exit, including a crash.
    pub(super) fn gate(&self) -> Result<File> {
        let p = self.0.join("publishing.lock");
        if !plain_dir(self.0) {
            return Err(bad_home());
        }
        let file = match File::create_new(&p) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && plain_file(&p) => {
                OpenOptions::new()
                    .read(true)
                    .write(true)
                    .open(p)
                    .map_err(io_error)?
            }
            Err(_) => return Err(bad_home()),
        };
        fs4::FileExt::try_lock(&file).map_err(|_| {
            err(
                "busy",
                "private_home",
                "Another operator is publishing. Refresh and retry.",
            )
        })?;
        Ok(file)
    }
    fn dir(&self, id: &str) -> Result<PathBuf> {
        if !id_valid(id) {
            return Err(unavailable());
        }
        let p = self.0.join(id);
        if !plain_dir(&p) || disabled(&p) {
            return Err(unavailable());
        }
        Ok(p)
    }
    fn profile(&self, id: &str) -> Result<Profile> {
        let p = self.dir(id)?.join("active.json");
        if !plain_file(&p) {
            return Err(unavailable());
        }
        let record: Record =
            serde_json::from_slice(&read_limited(&p, 16384)?).map_err(|_| integrity())?;
        let v = record.profile;
        if v.version != 2
            || v.pin.id != id
            || v.pin.revision == 0
            || v.grants.is_empty()
            || v.grants.len() > 32
            || !name_valid(&v.name)
            || !(16000..=48000).contains(&v.rate)
            || !(5 * v.rate..=15 * v.rate).contains(&v.frames)
            || v.exact_transcript.as_ref().is_some_and(|s| !words(s, 600))
            || record.digest != sha256_hex(&v.bytes()?)
        {
            return Err(integrity());
        }
        Ok(v)
    }
    pub(super) fn get(&self, pin: &Pin, project: &str, local: bool) -> Result<Value> {
        let v = self
            .profile(&pin.id)
            .map_err(|e| if local { e } else { unavailable() })?;
        let info = v.summary(project, local).ok_or_else(unavailable)?;
        if &v.pin != pin {
            return Err(stale());
        }
        Ok(info)
    }
    pub(super) fn verify(&self, pin: &Pin) -> Result<(Profile, PathBuf)> {
        let v = self.profile(&pin.id)?;
        if v.pin != *pin {
            return Err(stale());
        }
        let path = self.dir(&pin.id)?.join("reference.wav");
        let data = read_limited(&path, LIMIT)?;
        if v.sha256 != sha256_hex(&data) {
            return Err(integrity());
        }
        let (_, rate, frames) = wav::check(&data, true)?;
        if v.rate != rate || v.frames != frames {
            return Err(integrity());
        }
        Ok((v, path))
    }
    pub(super) fn authorize(
        &self,
        pin: &Pin,
        project: &str,
        purpose: Purpose,
        local: bool,
    ) -> Result<(Profile, PathBuf)> {
        let info = self.get(pin, project, local)?;
        if !info["uses"]
            .as_array()
            .is_some_and(|uses| uses.contains(&json!(purpose)))
        {
            return Err(unavailable());
        }
        self.verify(pin)
    }
    pub(super) fn current(&self, pin: &Pin) -> Result<()> {
        if self.profile(&pin.id)?.pin != *pin {
            return Err(stale());
        }
        Ok(())
    }
    pub(super) fn list(&self, project: &str, local: bool) -> Result<Value> {
        let mut voices = Vec::new();
        let mut incomplete = Vec::new();
        for (i, e) in fs::read_dir(self.0).map_err(io_error)?.enumerate() {
            if i >= 8192 {
                return Err(err(
                    "capacity",
                    "private_home",
                    "Review storage limits locally.",
                ));
            }
            let f = e.map_err(io_error)?;
            let id = f.file_name().to_string_lossy().into_owned();
            if !id_valid(&id) || !plain_dir(&f.path()) {
                continue;
            }
            if disabled(&f.path())
                && !f.path().join("active.json").exists()
                && !f.path().join("reference.wav").exists()
            {
                continue;
            }
            match self.profile(&id) {
                Ok(v) => {
                    if let Some(info) = v.summary(project, local) {
                        voices.push(info);
                    }
                }
                Err(_) if local => incomplete.push(id),
                Err(_) => {}
            }
            if voices.len() + incomplete.len() > MAX_PROFILES {
                return Err(err(
                    "capacity",
                    "private_home",
                    "Review incomplete entries locally.",
                ));
            }
        }
        voices.sort_by_key(|v| (v["name"].to_string(), v["pin"]["id"].to_string()));
        let mut value = json!({"ok":true,"voices":voices});
        if local {
            value["needs_cleanup"] = json!(incomplete);
        }
        Ok(value)
    }
    // The last rename publishes the authorization. Earlier files alone are inert.
    fn publish(&self, v: Profile, project: &str) -> Result<Value> {
        let dir = self.dir(&v.pin.id)?;
        let info = v.summary(project, true).ok_or_else(integrity)?;
        let record = Record {
            digest: sha256_hex(&v.bytes()?),
            profile: v,
        };
        let bytes = serde_json::to_vec(&record).map_err(|_| integrity())?;
        let path = dir.join("active.json");
        let pending = dir.join("pending.json");
        if plain_file(&pending) {
            fs::remove_file(&pending).map_err(io_error)?;
        }
        save(&pending, &bytes)?;
        #[cfg(test)]
        tests::interrupt(self.0, "pending");
        fs::rename(pending, path).map_err(io_error)?;
        sync(&dir)?;
        sync(self.0)?;
        Ok(json!({"ok":true,"voice":info,"pin":info["pin"]}))
    }
    pub(super) fn enroll(
        &self,
        req: Enrollment,
        mono: Vec<u8>,
        rate: u32,
        frames: u32,
    ) -> Result<Value> {
        if !name_valid(&req.name) {
            return Err(err(
                "invalid_name",
                "name",
                "Use 1 to 40 English letters, digits, spaces, dashes or underscores.",
            ));
        }
        if req
            .exact_transcript
            .as_ref()
            .is_some_and(|s| !words(s, 600))
        {
            return Err(err(
                "invalid_transcript",
                "exact_transcript",
                "Provide the exact speaker-supplied English transcript or omit it.",
            ));
        }
        let project = req.grant.project.clone();
        let v = Profile {
            version: 2,
            pin: Pin {
                id: new_id()?,
                revision: 1,
            },
            name: req.name,
            permission: req.permission,
            grants: vec![req.grant],
            created_utc: now()?,
            sha256: sha256_hex(&mono),
            rate,
            frames,
            exact_transcript: req.exact_transcript,
        };
        let _guard = self.gate()?;
        let list = self.list(&project, true)?;
        if list["voices"].as_array().unwrap().len()
            + list["needs_cleanup"].as_array().unwrap().len()
            >= MAX_PROFILES
        {
            return Err(err(
                "capacity",
                "private_home",
                "Review the 256 private entries before adding another.",
            ));
        }
        let dir = self.0.join(&v.pin.id);
        fs::create_dir(&dir).map_err(io_error)?;
        save(&dir.join("reference.wav"), &mono)?;
        self.publish(v, &project)
    }
    pub(super) fn approve(&self, pin: &Pin, grant: Grant) -> Result<Value> {
        let _guard = self.gate()?;
        let (mut record, _) = self.verify(pin)?;
        let project = grant.project.clone();
        record
            .grants
            .retain(|g| g.project != project || g.purpose != grant.purpose);
        if record.grants.len() >= 32 {
            return Err(err(
                "capacity",
                "scope",
                "A speaker can have 32 project and use grants.",
            ));
        }
        record.grants.push(grant);
        record.pin.revision = record.pin.revision.checked_add(1).ok_or_else(stale)?;
        self.publish(record, &project)
    }
    pub(super) fn revoke(&self, id: &str) -> Result<Value> {
        if !id_valid(id) {
            return Err(unavailable());
        }
        let _guard = self.gate()?;
        let dir = self.0.join(id);
        if !plain_dir(&dir) {
            return Err(unavailable());
        }
        let flag = dir.join("revoked");
        if !plain_file(&flag) {
            save(&flag, b"revoked\n")?;
        }
        sync(&dir)?;
        #[cfg(test)]
        tests::interrupt(self.0, "revoked");
        for item in ["active.json", "pending.json", "reference.wav"] {
            let f = dir.join(item);
            if matches!(f.symlink_metadata(),Err(e) if e.kind()==std::io::ErrorKind::NotFound) {
                continue;
            }
            if !plain_file(&f) || fs::remove_file(f).is_err() {
                return Err(err(
                    "cleanup_pending",
                    "id",
                    "Voice disabled. Close readers and retry removal before exiting.",
                ));
            }
        }
        sync(&dir)?;
        Ok(json!({"ok":true,"revoked":true,"earlier_takes_retained":true}))
    }

    pub(super) fn finish(
        &self,
        job: &client::Job,
        original: &Profile,
        audio: worker::Output,
        cancel: &crate::ear_net::Cancel,
    ) -> Result<Value> {
        let mut receipts = Vec::new();
        if audio.wavs.len() != job.lines.len() {
            return Err(integrity());
        }
        let token = new_id()?;
        let take = format!("synthetic-{token}");
        let stage = tempfile::Builder::new()
            .prefix(".rendering-")
            .tempdir_in(self.0)
            .map_err(io_error)?;
        for (i, (data, line)) in audio.wavs.iter().zip(&job.lines).enumerate() {
            let (pcm, rate, frames) = wav::check(data, false)?;
            let hash = sha256_hex(&pcm);
            if hash == original.sha256 {
                return Err(err(
                    "replay",
                    "output",
                    "Provider returned the reference unchanged. Discarded.",
                ));
            }
            save(&stage.path().join(format!("line-{i}.wav")), &pcm)?;
            receipts.push(json!({"requested_direction":line.direction,"sample_rate":rate,"frames":frames,"sha256":hash}));
        }
        let receipt = json!({"kind":"duck-echo-synthetic-voice","version":2,"provider":"voxcpm2","generated":true,
            "scope":"private_local","purpose":job.purpose,"pin":job.pin,"transcript_assisted":job.transcript_assisted,
            "created_utc":now()?,"lines":receipts,"measurements":audio.metrics});
        save(
            &stage.path().join("receipt.json"),
            &serde_json::to_vec(&receipt).map_err(|_| integrity())?,
        )?;
        sync(stage.path())?;
        let _guard = self.gate()?;
        if self
            .authorize(&job.pin, &job.project, job.purpose, job.local)?
            .0
            != *original
        {
            return Err(integrity());
        }
        if cancel.is_cancelled() {
            return Err(err("cancelled", "job", "No new take was published."));
        }
        let dest = self.0.join(&take);
        if dest.try_exists().map_err(io_error)? {
            return Err(integrity());
        }
        fs::rename(stage.path(), dest).map_err(io_error)?;
        sync(self.0)?;
        Ok(json!({"ok":true,"take":take,"receipt":receipt}))
    }
}
