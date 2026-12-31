//! Exact byte comparisons. Equal sizes and timestamps alone never imply equality.
use super::*;
pub fn difference(
    a: &mut Source,
    b: &mut Source,
    start: u64,
    reverse: bool,
    mut step: impl FnMut(u64) -> Result<()>,
) -> Result<Option<u64>> {
    let len = a.stamp.len.max(b.stamp.len);
    let mut at = start.min(len);
    while if reverse { at > 0 } else { at < len } {
        step(at)?;
        let base = if reverse {
            at.saturating_sub(WINDOW as u64)
        } else {
            at
        };
        let n = if reverse {
            (at - base) as usize
        } else {
            (len - at).min(WINDOW as u64) as usize
        };
        let x = a.read(base, n)?;
        let y = b.read(base, n)?;
        let mut it = (0..n).filter(|&i| x.get(i) != y.get(i));
        let hit = if reverse { it.next_back() } else { it.next() };
        if let Some(i) = hit {
            a.verify()?;
            b.verify()?;
            return Ok(Some(base + i as u64));
        }
        at = if reverse { base } else { base + n as u64 };
    }
    a.verify()?;
    b.verify()?;
    Ok(None)
}

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Status {
    Added,
    Missing,
    Changed,
    Equal,
    Unreadable,
}
pub fn tree(
    a: &Path,
    b: &Path,
    mut step: impl FnMut() -> Result<()>,
    mut emit: impl FnMut(&Path, Status) -> Result<()>,
) -> Result<()> {
    use Status::*;
    // Keep only the active directory iterators. Never follow a symlink into another tree.
    let mut stack = vec![(PathBuf::new(), false, fs::read_dir(a)?)];
    while let Some((dir, right, entries)) = stack.last_mut() {
        step()?;
        let Some(entry) = entries.next() else {
            if !*right {
                *right = true;
                if let Ok(next) = fs::read_dir(b.join(&*dir)) {
                    *entries = next;
                    continue;
                }
                emit(dir, Unreadable)?;
            }
            stack.pop();
            continue;
        };
        let Ok(entry) = entry else {
            emit(dir, Unreadable)?;
            continue;
        };
        let rel = dir.join(entry.file_name());
        let (x, y) = (a.join(&rel), b.join(&rel));
        let left = fs::symlink_metadata(&x);
        if *right {
            if left.is_err_and(|e| e.kind() == io::ErrorKind::NotFound) {
                emit(&rel, Added)?
            }
            continue;
        }
        let (Ok(l), r) = (left, fs::symlink_metadata(&y)) else {
            emit(&rel, Unreadable)?;
            continue;
        };
        let r = match r {
            Ok(r) => r,
            Err(e) => {
                emit(
                    &rel,
                    if e.kind() == io::ErrorKind::NotFound {
                        Missing
                    } else {
                        Unreadable
                    },
                )?;
                continue;
            }
        };
        if l.is_symlink() || r.is_symlink() {
            emit(&rel, Unreadable)?;
            continue;
        }
        if l.is_dir() && r.is_dir() {
            if stack.len() >= 128 {
                emit(&rel, Unreadable)?;
                continue;
            }
            match fs::read_dir(x) {
                Ok(next) => stack.push((rel, false, next)),
                Err(_) => emit(&rel, Unreadable)?,
            }
            continue;
        }
        let status = if l.is_file() && r.is_file() {
            let result = (|| {
                difference(
                    &mut Source::open(&x)?,
                    &mut Source::open(&y)?,
                    0,
                    false,
                    |_| step(),
                )
            })();
            match result {
                Ok(None) => Equal,
                Ok(Some(_)) => Changed,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => return Err(e),
                Err(_) => Unreadable,
            }
        } else if l.is_dir() != r.is_dir() {
            Changed
        } else {
            Unreadable
        };
        emit(&rel, status)?;
    }
    Ok(())
}
