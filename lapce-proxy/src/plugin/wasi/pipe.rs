use std::{
    collections::VecDeque,
    io,
    pin::Pin,
    sync::Arc,
    task::{Context, Poll},
};

use bytes::Bytes;
use parking_lot::Mutex;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use wasmtime_wasi::{
    async_trait,
    cli::{IsTerminal, StdinStream, StdoutStream},
    p2::{InputStream, OutputStream, Pollable, StreamError, StreamResult},
};

/// What one side has written and the other not read yet. A clone is the same pipe.
#[derive(Clone, Default)]
pub struct WasiPipe(Arc<Mutex<VecDeque<u8>>>);

impl WasiPipe {
    pub fn write(&self, bytes: &[u8]) {
        self.0.lock().extend(bytes);
    }

    pub fn read(&self, len: usize) -> Vec<u8> {
        let mut bytes = self.0.lock();
        let len = len.min(bytes.len());
        bytes.drain(..len).collect()
    }

    pub fn read_all(&self) -> Vec<u8> {
        self.read(usize::MAX)
    }
}

impl IsTerminal for WasiPipe {
    fn is_terminal(&self) -> bool {
        false
    }
}

impl StdinStream for WasiPipe {
    fn async_stream(&self) -> Box<dyn AsyncRead + Send + Sync> {
        Box::new(self.clone())
    }

    fn p2_stream(&self) -> Box<dyn InputStream> {
        Box::new(self.clone())
    }
}

impl StdoutStream for WasiPipe {
    fn async_stream(&self) -> Box<dyn AsyncWrite + Send + Sync> {
        Box::new(self.clone())
    }

    fn p2_stream(&self) -> Box<dyn OutputStream> {
        Box::new(self.clone())
    }
}

#[async_trait]
impl Pollable for WasiPipe {
    async fn ready(&mut self) {}
}

#[async_trait]
impl InputStream for WasiPipe {
    fn read(&mut self, size: usize) -> StreamResult<Bytes> {
        let bytes = WasiPipe::read(self, size);
        if bytes.is_empty() && size > 0 {
            // The end for the read in hand alone: the next message can be read all the same.
            return Err(StreamError::Closed);
        }
        Ok(bytes.into())
    }
}

#[async_trait]
impl OutputStream for WasiPipe {
    fn write(&mut self, bytes: Bytes) -> StreamResult<()> {
        WasiPipe::write(self, &bytes);
        Ok(())
    }

    fn flush(&mut self) -> StreamResult<()> {
        Ok(())
    }

    fn check_write(&mut self) -> StreamResult<usize> {
        Ok(1 << 20)
    }
}

impl AsyncRead for WasiPipe {
    fn poll_read(
        self: Pin<&mut Self>,
        _: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        buf.put_slice(&WasiPipe::read(&self, buf.remaining()));
        Poll::Ready(Ok(()))
    }
}

impl AsyncWrite for WasiPipe {
    fn poll_write(
        self: Pin<&mut Self>,
        _: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        WasiPipe::write(&self, buf);
        Poll::Ready(Ok(buf.len()))
    }

    fn poll_flush(
        self: Pin<&mut Self>,
        _: &mut Context<'_>,
    ) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(
        self: Pin<&mut Self>,
        _: &mut Context<'_>,
    ) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}
