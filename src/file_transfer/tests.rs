use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use russh_sftp::{
    client::SftpSession,
    protocol::{Attrs, Data, File, FileAttributes, Handle, Name, OpenFlags, Status, StatusCode},
    server,
};

use super::{Transfer, copy, open_session};

const CHILDREN: usize = 16;
const CONTENT: &[u8] = b"small file";

// Count protocol requests, independent of machine speed or network latency.
#[derive(Default)]
struct Fixture {
    lookups: Arc<AtomicUsize>,
    listed: bool,
}

impl server::Handler for Fixture {
    type Error = StatusCode;

    fn unimplemented(&self) -> Self::Error {
        StatusCode::OpUnsupported
    }

    async fn lstat(&mut self, id: u32, path: String) -> Result<Attrs, StatusCode> {
        self.lookups.fetch_add(1, Ordering::Relaxed);
        let mut attrs = FileAttributes::default();
        match path.as_str() {
            "/folder" => attrs.set_dir(true),
            "/link" => attrs.set_symlink(true),
            _ => {
                attrs.set_regular(true);
                attrs.size = Some(CONTENT.len() as u64 + u64::from(path == "/short"));
            }
        }
        Ok(Attrs { id, attrs })
    }

    async fn opendir(&mut self, id: u32, handle: String) -> Result<Handle, StatusCode> {
        Ok(Handle { id, handle })
    }

    async fn readdir(&mut self, id: u32, _: String) -> Result<Name, StatusCode> {
        if self.listed {
            return Err(StatusCode::Eof);
        }
        self.listed = true;
        Ok(Name {
            id,
            files: (0..CHILDREN).map(|n| File::dummy(n.to_string())).collect(),
        })
    }

    async fn open(
        &mut self,
        id: u32,
        handle: String,
        _: OpenFlags,
        _: FileAttributes,
    ) -> Result<Handle, StatusCode> {
        Ok(Handle { id, handle })
    }

    async fn read(&mut self, id: u32, _: String, offset: u64, _: u32) -> Result<Data, StatusCode> {
        if offset > 0 {
            return Err(StatusCode::Eof);
        }
        Ok(Data {
            id,
            data: CONTENT.to_vec(),
        })
    }

    async fn close(&mut self, _: u32, _: String) -> Result<Status, StatusCode> {
        Err(StatusCode::Ok)
    }
}

async fn fixture_session() -> anyhow::Result<(SftpSession, Arc<AtomicUsize>)> {
    let fixture = Fixture::default();
    let lookups = fixture.lookups.clone();
    let (client, server) = tokio::io::duplex(65536);
    server::run(server, fixture).await;
    Ok((open_session(client, 5).await?, lookups))
}

#[tokio::test]
async fn download_inspects_each_source_once() -> anyhow::Result<()> {
    let (session, lookups) = fixture_session().await?;
    let output = tempfile::tempdir()?;
    let download = |name: &str| Transfer::Download {
        remote: format!("/{name}"),
        local: output.path().to_owned(),
    };
    let mut totals = Vec::new();
    for (name, count) in [("one", 1), ("folder", CHILDREN)] {
        let copied = copy(&session, download(name), true, |p| {
            if p.bytes == 0 {
                totals.push(p.total);
            }
        })
        .await?;
        assert_eq!(copied, count as u64);
    }
    assert_eq!(totals, vec![Some(CONTENT.len() as u64); CHILDREN + 1]);
    assert_eq!(std::fs::read(output.path().join("one"))?, CONTENT);
    for n in 0..CHILDREN {
        assert_eq!(
            std::fs::read(output.path().join(format!("folder/{n}")))?,
            CONTENT
        );
    }
    assert_eq!(lookups.load(Ordering::Relaxed), CHILDREN + 2);
    Ok(())
}

#[tokio::test]
async fn download_rejects_links_short_reads_and_existing_targets() -> anyhow::Result<()> {
    let (session, _) = fixture_session().await?;
    let output = tempfile::tempdir()?;
    let existing = output.path().join("existing");
    std::fs::write(&existing, b"original")?;
    for (name, expected) in [
        ("link", "only regular files"),
        ("short", "file size changed"),
        ("existing", "choose a different name"),
    ] {
        let transfer = Transfer::Download {
            remote: format!("/{name}"),
            local: output.path().to_owned(),
        };
        let error = copy(&session, transfer, false, |_| {}).await.unwrap_err();
        assert!(format!("{error:#}").contains(expected), "{error:#}");
    }
    assert_eq!(std::fs::read(existing)?, b"original");
    assert_eq!(std::fs::read_dir(output.path())?.count(), 1);
    Ok(())
}
