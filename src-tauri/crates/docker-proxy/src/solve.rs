//! BuildKit v0.35.1 control.proto, gateway.proto and ops.proto. Inspect
//! selected LLB fields in place because vertex digests cover the raw bytes.
//! Unknown outer fields and duplicate map keys fail closed.
use crate::{Error, Result, deny, images::Tag};
use std::collections::{BTreeMap, BTreeSet};

pub const MAX: usize = 4 * 1024 * 1024;
const INVALID: Error = Error::Denied("invalid BuildKit message");
type Attrs<'a> = BTreeMap<&'a str, &'a str>;

fn number(data: &mut &[u8]) -> Result<u64> {
    let mut value = 0;
    for shift in (0..64).step_by(7) {
        let (&b, tail) = data.split_first().ok_or(INVALID)?;
        *data = tail;
        if shift == 63 && b > 1 {
            return Err(INVALID);
        }
        value |= u64::from(b & 127) << shift;
        if b < 128 {
            return if shift > 0 && b == 0 { Err(INVALID) } else { Ok(value) };
        }
    }
    Err(INVALID)
}

enum Field<'a> {
    Bytes(&'a [u8]),
    Int(u64),
}
impl<'a> Field<'a> {
    fn bytes(self) -> Result<&'a [u8]> {
        match self {
            Self::Bytes(b) => Ok(b),
            _ => Err(INVALID),
        }
    }
    fn text(self) -> Result<&'a str> {
        std::str::from_utf8(self.bytes()?).ok().filter(|s| !s.contains('\0')).ok_or(INVALID)
    }
}
// The list of repeatable field numbers is specific to each message.
fn fields<'a>(mut data: &'a [u8], repeated: &[u64], mut visit: impl FnMut(u64, Field<'a>, &'a [u8]) -> Result<()>) -> Result<()> {
    let mut seen = 0_u64;
    let mut count = 0;
    while !data.is_empty() {
        let start = data;
        let key = number(&mut data)?;
        let n = key >> 3;
        count += 1;
        if count > 4096 || !(1..64).contains(&n) || (seen & (1 << n) != 0 && !repeated.contains(&n)) {
            return Err(INVALID);
        }
        seen |= 1 << n;
        let value = match key & 7 {
            0 => Field::Int(number(&mut data)?),
            2 => {
                let len = usize::try_from(number(&mut data)?).map_err(|_| INVALID)?;
                let (b, tail) = data.split_at_checked(len).ok_or(INVALID)?;
                data = tail;
                Field::Bytes(b)
            }
            _ => return Err(INVALID),
        };
        visit(n, value, &start[..start.len() - data.len()])?;
    }
    Ok(())
}

fn attr<'a>(map: &mut Attrs<'a>, data: &'a [u8]) -> Result<()> {
    let (mut key, mut val) = ("", "");
    fields(data, &[], |n, f, _| {
        match n {
            1 => key = f.text()?,
            2 => val = f.text()?,
            _ => return Err(INVALID),
        }
        Ok(())
    })?;
    if key.is_empty() || map.insert(key, val).is_some() {
        return Err(INVALID);
    }
    Ok(())
}

#[derive(Default, PartialEq)]
struct Exporter<'a> {
    kind: &'a str,
    opts: Attrs<'a>,
}
impl<'a> Exporter<'a> {
    fn parse(data: &'a [u8]) -> Result<Self> {
        let mut ex = Self::default();
        fields(data, &[2], |n, f, _| {
            match n {
                1 => ex.kind = f.text()?,
                2 => attr(&mut ex.opts, f.bytes()?)?,
                _ => return Err(INVALID),
            }
            Ok(())
        })?;
        Ok(ex)
    }
    fn check(&self, tags: &mut BTreeSet<Tag>) -> Result<()> {
        match self.kind {
            // The session FileSync receiver chooses the destination.
            "local" | "tar" if self.opts.is_empty() => return Ok(()),
            "image" | "moby" => (),
            _ => return deny("unsupported exporter"),
        }
        for (&key, &value) in &self.opts {
            match (key, value) {
                ("name", names) => {
                    for (i, name) in names.split(',').enumerate() {
                        if i >= 32 {
                            return deny("too many build tags");
                        }
                        tags.insert(Tag::parse(name)?);
                        if tags.len() > 32 {
                            return deny("too many build tags");
                        }
                    }
                }
                ("push", "false")
                | ("prefer-image-digest" | "oci-mediatypes" | "oci-artifact" | "unpack" | "store" | "buildinfo-attrs", "true" | "false") => {
                }
                _ => return deny("unsupported exporter attribute"),
            }
        }
        Ok(())
    }
}

fn frontend(attrs: Attrs<'_>) -> Result<()> {
    for (key, value) in attrs {
        let k = key.to_ascii_lowercase();
        let v = value.to_ascii_lowercase();
        if matches!(
            k.as_str(),
            "entitlement"
                | "entitlements"
                | "network.host"
                | "security.insecure"
                | "add-hosts"
                | "extra-hosts"
                | "allow"
                | "security"
                | "security-mode"
                | "force-security-mode"
                | "cgroup-parent"
                | "ulimit"
                | "shm-size"
        ) || (matches!(k.as_str(), "network" | "network-mode" | "networkmode" | "force-network-mode")
            && !matches!(v.as_str(), "none" | "default"))
            || k.strip_prefix("label:").is_some_and(|s| s.starts_with("io.github.nrubinmosin.luna"))
        {
            return deny("unsafe build frontend option");
        }
    }
    Ok(())
}

pub fn payload(frame: &[u8]) -> Result<&[u8]> {
    let (head, data) = frame.split_at_checked(5).ok_or(INVALID)?;
    if head[0] != 0 || data.len() > MAX || head[1..] != (data.len() as u32).to_be_bytes() {
        return Err(INVALID);
    }
    Ok(data)
}
fn put(data: &mut Vec<u8>, n: u8, value: &[u8]) {
    let key = u16::from(n) * 8 + 2;
    if key >= 128 {
        data.push((key as u8) | 128);
        data.push((key >> 7) as u8);
    } else {
        data.push(key as u8);
    }
    let mut len = value.len();
    while len >= 128 {
        data.push((len as u8) | 128);
        len >>= 7
    }
    data.push(len as u8);
    data.extend_from_slice(value);
}
pub fn scoped(prefix: &str, id: &str) -> Result<String> {
    if id.len() > 128 || !crate::model::identifier(id) {
        return Err(INVALID);
    }
    Ok(format!("{prefix}{id}"))
}

fn source(data: &[u8]) -> Result<()> {
    let mut attrs = Attrs::new();
    fields(data, &[2], |n, f, _| match (n, f) {
        (1, Field::Bytes(_)) => Ok(()),
        (2, v) => attr(&mut attrs, v.bytes()?),
        _ => Err(INVALID),
    })?;
    if attrs.contains_key("oci.session") || attrs.contains_key("oci.store") {
        return deny("explicit OCI source session or store refused");
    }
    Ok(())
}

// The Dockerfile frontend translates shm-size to a sized tmpfs at
// /dev/shm, not a Meta field. Keep ordinary scratch mounts usable.
fn mount(data: &[u8]) -> Result<()> {
    let mut dest = "";
    let mut sized = false;
    fields(data, &[], |n, f, _| {
        match n {
            3 => dest = f.text()?,
            19 => fields(f.bytes()?, &[], |i, v, _| match (i, v) {
                (1, Field::Int(_)) => {
                    sized = true;
                    Ok(())
                }
                _ => Err(INVALID),
            })?,
            _ => (),
        }
        Ok(())
    })?;
    let path = std::path::Path::new(dest);
    if sized && (!path.is_absolute() || path == std::path::Path::new("/dev/shm") || dest.split('/').any(|p| p == "..")) {
        return deny("unsupported shared memory mount");
    }
    Ok(())
}
fn exec(data: &[u8]) -> Result<()> {
    fields(data, &[2, 5, 6], |n, f, _| match n {
        1 => fields(f.bytes()?, &[1, 2, 6, 12], |i, _, _| match i {
            9 | 10 => deny("LLB ulimit or cgroup parent refused"),
            _ => Ok(()),
        }),
        2 => mount(f.bytes()?),
        _ => Ok(()),
    })
}
fn definition(data: &[u8], depth: usize) -> Result<()> {
    if depth > 8 {
        return deny("too many nested build definitions");
    }
    fields(data, &[1, 2], |n, f, _| match (n, f) {
        (1, v) => fields(v.bytes()?, &[1], |i, op, _| match (i, op) {
            (2, e) => exec(e.bytes()?),
            (3, s) => source(s.bytes()?),
            (5, b) => fields(b.bytes()?, &[2, 4], |j, field, _| match j {
                3 => definition(field.bytes()?, depth + 1),
                _ => Ok(()),
            }),
            (1 | 4 | 6..=8 | 10 | 11, Field::Bytes(_)) => Ok(()),
            _ => Err(INVALID),
        }),
        (2 | 3, Field::Bytes(_)) => Ok(()),
        _ => Err(INVALID),
    })
}
fn frontend_input(data: &[u8]) -> Result<()> {
    fields(data, &[], |n, f, _| match (n, f) {
        (1, Field::Bytes(_)) => Ok(()),
        (2, v) => definition(v.bytes()?, 0),
        _ => Err(INVALID),
    })
}

pub struct Checked {
    pub frame: Vec<u8>,
    pub tags: BTreeSet<Tag>,
}
#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Solve,
    Gateway,
    Resolve,
    Source,
    Status,
    Relay,
}
pub fn check(frame: &[u8], kind: Kind, prefix: &str) -> Result<Checked> {
    let data = payload(frame)?;
    let mut out = vec![0; 5];
    let mut tags = BTreeSet::new();
    let mut attrs = Attrs::new();
    if kind == Kind::Resolve {
        // gateway.ResolveImageConfigRequest may select an OCI store
        // through a session other than the one on the parent Solve.
        fields(data, &[8], |n, f, raw| {
            match (n, f) {
                (1..=4 | 8, Field::Bytes(_)) | (5, Field::Int(_)) => out.extend_from_slice(raw),
                (6, v) => put(&mut out, 6, scoped(prefix, v.text()?)?.as_bytes()),
                (7, v) => {
                    // The client looks up StoreID within the selected session.
                    v.text()?;
                    out.extend_from_slice(raw);
                }
                _ => return Err(INVALID),
            }
            Ok(())
        })?;
        return finish(out, tags);
    }
    if kind == Kind::Source {
        fields(data, &[8], |n, f, _| match (n, f) {
            (1, v) => source(v.bytes()?),
            (2..=8, Field::Bytes(_)) => Ok(()),
            _ => Err(INVALID),
        })?;
        return Ok(Checked { frame: frame.to_vec(), tags });
    }
    if kind == Kind::Gateway {
        fields(data, &[3, 12, 13, 15], |n, f, _| {
            match (n, f) {
                (3, v) => attr(&mut attrs, v.bytes()?)?,
                (1, v) => definition(v.bytes()?, 0)?,
                (13, v) => frontend_input(v.bytes()?)?,
                (2 | 12 | 15, Field::Bytes(_)) | (5 | 6 | 14, Field::Int(0 | 1)) => (),
                _ => return Err(INVALID),
            }
            Ok(())
        })?;
        frontend(attrs)?;
        return Ok(Checked { frame: frame.to_vec(), tags });
    }
    let mut old = Exporter::default();
    let mut exporters = Vec::new();
    let mut has_ref = false;
    fields(data, &[4, 7, 9, 10, 13], |n, f, raw| {
        if n == 1 {
            put(&mut out, 1, scoped(prefix, f.text()?)?.as_bytes());
            has_ref = true;
            return Ok(());
        }
        if kind != Kind::Solve {
            return Err(INVALID);
        }
        match (n, f) {
            (3, v) => old.kind = v.text()?,
            (4, v) => attr(&mut old.opts, v.bytes()?)?,
            (7, v) => attr(&mut attrs, v.bytes()?)?,
            (8, v) => fields(v.bytes()?, &[4, 5], |i, entry, _| match i {
                4 => {
                    if Exporter::parse(entry.bytes()?)?.kind == "inline" {
                        Ok(())
                    } else {
                        deny("unsupported cache exporter")
                    }
                }
                5 => entry.bytes().map(|_| ()),
                _ => deny("unsupported cache exporter"),
            })?,
            (9, _) => return deny("build entitlements refused"),
            (13, v) if exporters.len() < 32 => exporters.push(Exporter::parse(v.bytes()?)?),
            (5 | 15, v) => {
                put(&mut out, n as u8, scoped(prefix, v.text()?)?.as_bytes());
                return Ok(());
            }
            (2, v) => definition(v.bytes()?, 0)?,
            (10, v) => frontend_input(v.bytes()?)?,
            (6 | 12, Field::Bytes(_)) | (11, Field::Int(0 | 1)) | (16, Field::Int(_)) | (14 | 17, Field::Int(0)) => (),
            _ => return Err(INVALID),
        }
        out.extend_from_slice(raw);
        Ok(())
    })?;
    if !has_ref {
        return Err(INVALID);
    }
    frontend(attrs)?;
    if !old.kind.is_empty() || !old.opts.is_empty() {
        old.check(&mut tags)?;
        // Buildx mirrors its first exporter in the deprecated fields.
        if exporters.first().is_some_and(|e| *e != old) {
            return deny("conflicting exporters");
        }
    }
    for exporter in exporters {
        exporter.check(&mut tags)?
    }
    finish(out, tags)
}
fn finish(mut out: Vec<u8>, tags: BTreeSet<Tag>) -> Result<Checked> {
    if out.len() > MAX + 5 {
        return Err(INVALID);
    }
    let len = (out.len() - 5) as u32;
    out[1..5].copy_from_slice(&len.to_be_bytes());
    Ok(Checked { frame: out, tags })
}

pub fn digest(frame: &[u8]) -> Result<&str> {
    let mut attrs = Attrs::new();
    fields(payload(frame)?, &[1], |n, f, _| {
        if n != 1 {
            return Err(INVALID);
        }
        attr(&mut attrs, f.bytes()?)
    })?;
    attrs.get("containerimage.digest").copied().ok_or(INVALID)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    fn field(n: u8, s: &[u8]) -> Vec<u8> {
        let mut out = vec![];
        put(&mut out, n, s);
        out
    }
    fn pair(n: u8, key: &str, v: &str) -> Vec<u8> {
        field(n, &[field(1, key.as_bytes()), field(2, v.as_bytes())].concat())
    }
    fn export(kind: &str, attrs: &[(&str, &str)]) -> Vec<u8> {
        let mut data = field(1, kind.as_bytes());
        for (k, v) in attrs {
            data.extend(pair(2, k, v))
        }
        field(13, &data)
    }
    fn frame(data: &[u8]) -> Vec<u8> {
        let mut out = vec![0];
        out.extend((data.len() as u32).to_be_bytes());
        out.extend(data);
        out
    }
    pub(crate) fn tagged_frames(id: &str) -> (Vec<u8>, Vec<u8>) {
        let request = frame(&[field(1, b"job"), export("moby", &[("name", "target")])].concat());
        let reply = frame(&pair(1, "containerimage.digest", id));
        (request, reply)
    }
    fn solve(fields: &[Vec<u8>]) -> Result<Checked> {
        check(&frame(&[field(1, b"job"), fields.concat()].concat()), Kind::Solve, "local-")
    }
    #[test]
    fn current_and_legacy_exporters_and_scoped_ids() {
        let legacy = [field(3, b"moby"), pair(4, "name", "a,b:dev")];
        assert_eq!(solve(&legacy).unwrap().tags.len(), 2);
        let checked = solve(&[
            legacy.concat(),
            field(5, b"session"),
            export("moby", &[("name", "a,b:dev")]),
            export("image", &[("name", "localhost:5000/c,abc/d:dst")]),
            export("tar", &[]),
            export("local", &[]),
        ])
        .unwrap();
        assert_eq!(checked.tags.len(), 4);
        let body = payload(&checked.frame).unwrap();
        assert!(body.starts_with(&[field(1, b"local-job"), legacy.concat(), field(5, b"local-session")].concat()));
        assert!(solve(&[legacy.concat(), export("moby", &[("name", "other")])]).is_err());
        assert!(solve(&[field(3, b"moby"), pair(4, "name", "*")]).is_err());
        let reply = frame(&pair(1, "containerimage.digest", "result"));
        assert_eq!(digest(&reply).unwrap(), "result");
        let status = check(&frame(&field(1, b"job")), Kind::Status, "local-").unwrap();
        assert_eq!(status.frame, frame(&field(1, b"local-job")));
    }
    #[test]
    fn every_exporter_is_checked() {
        let safe = export("moby", &[("name", "valid")]);
        for bad in [
            export("moby", &[("name", "a,*,b")]),
            export("image", &[("name", "a,,b")]),
            export("moby", &[("name", "$TAG")]),
            export("unknown", &[]),
            export("moby", &[("push", "true")]),
            export("moby", &[("name", "x"), ("name", "y")]),
            export("moby", &[("dangling-name-prefix", "p")]),
            export("local", &[("dest", "/tmp")]),
            export("tar", &[("output", "f")]),
            field(8, &field(4, &field(1, b"registry"))),
            vec![14 << 3, 1],
        ] {
            assert!(solve(&[safe.clone(), bad]).is_err())
        }
    }
    #[test]
    fn entitlements_and_frontend_options() {
        for value in ["network.host", "security.insecure", "device"] {
            assert!(solve(&[field(9, value.as_bytes())]).is_err())
        }
        for (key, value) in [
            ("force-network-mode", "host"),
            ("security", "insecure"),
            ("allow", "network.host"),
            ("entitlements", "security.insecure"),
            ("add-hosts", "x"),
            ("cgroup-parent", "system"),
            ("ulimit", "nofile"),
            ("shm-size", "1000"),
        ] {
            assert!(solve(&[pair(7, key, value)]).is_err());
            assert!(check(&frame(&pair(3, key, value)), Kind::Gateway, "p").is_err());
        }
        assert!(solve(&[pair(7, "force-network-mode", "none")]).is_ok());
    }
    #[test]
    fn scoped_resolution_and_unrelated_build_args() {
        let resolve = |id: &[u8], store: &[u8]| frame(&[field(6, id), field(7, store)].concat());
        let store = b"client:store/path";
        assert_eq!(check(&resolve(b"id", store), Kind::Resolve, "here-").unwrap().frame, resolve(b"here-id", store));
        for other in ["", "here-../other"] {
            assert!(check(&resolve(other.as_bytes(), store), Kind::Resolve, "here-").is_err())
        }
        assert!(check(&resolve(b"id", b"\xff"), Kind::Resolve, "here-").is_err());
        assert!(check(&frame(&field(1, b"alpine")), Kind::Resolve, "here-").is_ok());
        assert!(solve(&[pair(7, "build-arg:NETWORK_NAME", "custom")]).is_ok());
        assert!(check(&frame(&pair(3, "build-arg:NETWORK_NAME", "custom")), Kind::Gateway, "p").is_ok());
    }
    #[test]
    fn raw_definitions_checked_in_both_solve_methods() {
        let meta = |i, value: &[u8]| field(2, &field(1, &field(i, value)));
        let tmpfs = |dest: &[u8], options: &[u8]| field(2, &field(2, &[field(3, dest), vec![48, 4], field(19, options)].concat()));
        let sized = |dest: &[u8]| tmpfs(dest, &[8, 1]);
        let raw = |op: &[u8]| field(1, op);
        let all = |def: &[u8], allowed: bool| {
            let input = [field(1, b"ctx"), field(2, def)].concat();
            assert_eq!(solve(&[field(2, def)]).is_ok(), allowed);
            assert_eq!(solve(&[field(10, &input)]).is_ok(), allowed);
            for item in [field(1, def), field(13, &input)] {
                assert_eq!(check(&frame(&item), Kind::Gateway, "p").is_ok(), allowed)
            }
        };
        all(&raw(&meta(1, b"run")), true);
        all(&raw(&sized(b"/tmp")), true);
        all(&raw(&tmpfs(b"/dev/shm", &[])), true);
        for bad in [
            meta(9, &field(1, b"nofile")),
            meta(10, b"parent"),
            sized(b"/dev/shm"),
            sized(b"//dev/./shm/"),
            sized(b"/dev/a/../shm"),
            vec![18, 3, 10],
        ] {
            all(&raw(&bad), false);
            all(&raw(&field(5, &field(3, &raw(&bad)))), false);
        }
        let mut nested = raw(&meta(1, b"run"));
        for _ in 0..9 {
            nested = raw(&field(5, &field(3, &nested)))
        }
        all(&nested, false);
        for k in ["oci.session", "oci.store", "image.resolvemode"] {
            let src = [field(1, b"oci-layout://image"), pair(2, k, "v")].concat();
            let allowed = k == "image.resolvemode";
            all(&raw(&field(3, &src)), allowed);
            assert_eq!(check(&frame(&field(1, &src)), Kind::Source, "p").is_ok(), allowed);
        }
    }
    #[test]
    fn bounded_malformed_frames() {
        let good = frame(&[field(1, b"job"), export("moby", &[("name", "image")])].concat());
        for end in 0..good.len() {
            assert!(check(&good[..end], Kind::Solve, "").is_err())
        }
        let mut compressed = good.clone();
        compressed[0] = 1;
        for data in [
            compressed,
            frame(&vec![0; MAX + 1]),
            [good.clone(), good.clone()].concat(),
            frame(&[0xff; 11]),
            frame(&[10, 0x80, 0]),
            frame(&[10, 1, 255]),
            frame(&[10, 1, b'a', 10, 1, b'b']),
            frame(&[10, 1, b'a', 0xf8, 1, 1]),
        ] {
            assert!(check(&data, Kind::Solve, "").is_err())
        }
        // Perturb every octet, including the frame length and wire types.
        for i in 0..good.len() {
            for byte in 0..=255 {
                let mut data = good.clone();
                data[i] = byte;
                if let Ok(v) = check(&data, Kind::Solve, "ns-") {
                    assert!(payload(&v.frame).is_ok())
                }
            }
        }
    }
}
