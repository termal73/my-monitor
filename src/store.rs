//! Valores que tenía el monitor antes de usar la app, para poder volver siempre a ellos.
use crate::{catalog::all_codes, worker::Values};
use std::{
    collections::BTreeMap,
    fs,
    io::{self, ErrorKind, Read, Write},
    path::{Path, PathBuf},
};

pub fn path() -> Option<PathBuf> {
    #[cfg(windows)]
    let base = PathBuf::from(std::env::var_os("APPDATA")?);
    #[cfg(not(windows))]
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".config")))?;
    // Una ruta relativa apuntaría a la carpeta actual.
    base.is_absolute().then(|| base.join("mymonitor").join("originales.json"))
}

/// `Ok(None)` solo si nunca se guardó. Un archivo dañado es un error: no debe pisarse.
pub fn load(p: &Path) -> io::Result<Option<Values>> {
    let mut text = String::new();
    match fs::File::open(p) {
        Ok(f) => f.take(64 * 1024).read_to_string(&mut text)?,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let raw: BTreeMap<String, u16> = serde_json::from_str(&text)?;
    // Solo ajustes conocidos: el archivo no puede hacer que se escriba en otro código.
    Ok(Some(all_codes().filter_map(|c| Some((c, *raw.get(&c.to_string())?))).collect()))
}

pub fn save(p: &Path, map: &Values) -> io::Result<()> {
    let raw: BTreeMap<String, u16> = map.iter().map(|(c, v)| (c.to_string(), *v)).collect();
    fs::create_dir_all(p.parent().unwrap_or(p))?;
    // Nombre propio de cada proceso y datos en disco antes de cambiar el nombre: nunca queda a medias.
    let tmp = p.with_extension(format!("{}.tmp", std::process::id()));
    let data = serde_json::to_vec_pretty(&raw)?;
    let write = || {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(&data)?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp, p)
    };
    write().inspect_err(|_| {
        fs::remove_file(&tmp).ok();
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ddc::Code;

    #[test]
    fn round_trip_damage_and_unknown_codes() {
        let dir = std::env::temp_dir().join(format!("mymonitor-test-{}", std::process::id()));
        let p = dir.join("o.json");
        assert!(load(&p).unwrap().is_none());
        let v = Values::from([(Code::Std(0x10), 80), (Code::Tpv(0x12), 2)]);
        save(&p, &v).unwrap();
        assert_eq!(load(&p).unwrap(), Some(v));
        fs::write(&p, r#"{"10":50,"04":1,"D6":5}"#).unwrap();
        assert_eq!(load(&p).unwrap(), Some(Values::from([(Code::Std(0x10), 50)])));
        fs::write(&p, "{\"10\":").unwrap();
        assert!(load(&p).is_err());
        fs::remove_file(&p).unwrap();
        fs::remove_dir(&dir).unwrap();
    }
}
