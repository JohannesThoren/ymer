use std::sync::Mutex;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::Duration;

use super::{HttpError, HttpRequest, HttpResponse};

const TIMEOUT: Duration = Duration::from_secs(10);

/// Ett förfrågan på väg. Mutexen gör den `Sync` så den kan ligga i en ECS-resurs.
pub struct Pending {
    result: Mutex<Receiver<Result<HttpResponse, HttpError>>>,
}

impl Pending {
    /// `Some` en enda gång: när svaret (eller felet) kommit. Därefter `None`.
    pub fn poll(&mut self) -> Option<Result<HttpResponse, HttpError>> {
        match self.result.get_mut().ok()?.try_recv() {
            Ok(r) => Some(r),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => None,
        }
    }
}

pub fn send(req: HttpRequest) -> Pending {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        // Mottagaren kan vara borta om spelet gått vidare; då är svaret oviktigt.
        let _ = tx.send(run(req));
    });
    Pending {
        result: Mutex::new(rx),
    }
}

fn run(req: HttpRequest) -> Result<HttpResponse, HttpError> {
    let agent = ureq::AgentBuilder::new().timeout(TIMEOUT).build();
    let mut request = agent.request(&req.method, &req.url);
    for (name, value) in &req.headers {
        request = request.set(name, value);
    }
    let response = match request.send_bytes(&req.body) {
        Ok(r) => r,
        Err(ureq::Error::Status(_, r)) => r,
        Err(ureq::Error::Transport(t)) => return Err(HttpError(t.to_string())),
    };
    let status = response.status();
    let mut body = Vec::new();
    std::io::Read::read_to_end(&mut response.into_reader(), &mut body)
        .map_err(|e| HttpError(e.to_string()))?;
    Ok(HttpResponse { status, body })
}
