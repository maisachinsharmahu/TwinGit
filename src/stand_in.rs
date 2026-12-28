//! A small web server that plays GitHub or Google in the tests.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, Default)]
pub struct Ask {
    pub method: String,
    pub path: String,
    pub head: HashMap<String, String>,
    pub body: Vec<u8>,
}
pub struct Say {
    pub code: u16,
    pub head: Vec<(String, String)>,
    pub body: Vec<u8>,
}
impl Say {
    pub fn json(v: serde_json::Value) -> Self {
        Say {
            code: 200,
            head: vec![],
            body: v.to_string().into_bytes(),
        }
    }
    pub fn code(code: u16, text: &str) -> Self {
        let body = serde_json::json!({ "message": text })
            .to_string()
            .into_bytes();
        Say {
            code,
            head: vec![],
            body,
        }
    }
    pub fn with(mut self, k: &str, v: impl ToString) -> Self {
        self.head.push((k.into(), v.to_string()));
        self
    }
}

pub struct StandIn {
    pub base: String,
    pub asked: Arc<Mutex<Vec<Ask>>>,
}

pub fn serve(answer: impl Fn(&Ask, &str) -> Say + Send + Sync + 'static) -> StandIn {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    let (asked, answer) = (Arc::new(Mutex::new(vec![])), Arc::new(answer));
    let (all, me) = (asked.clone(), base.clone());
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            let (all, me, answer) = (all.clone(), me.clone(), answer.clone());
            std::thread::spawn(move || {
                let mut r = BufReader::new(s.try_clone().unwrap());
                let mut s = s;
                loop {
                    let mut line = String::new();
                    if r.read_line(&mut line).unwrap_or(0) == 0 {
                        return;
                    }
                    let mut w = line.split(' ');
                    let mut a = Ask {
                        method: w.next().unwrap().into(),
                        path: w.next().unwrap_or("").into(),
                        ..Default::default()
                    };
                    loop {
                        let mut h = String::new();
                        r.read_line(&mut h).unwrap();
                        let Some((k, v)) = h.trim().split_once(": ") else {
                            break;
                        };
                        a.head.insert(k.to_lowercase(), v.into());
                    }
                    let n = a
                        .head
                        .get("content-length")
                        .and_then(|n| n.parse().ok())
                        .unwrap_or(0);
                    a.body = vec![0; n];
                    r.read_exact(&mut a.body).unwrap();
                    all.lock().unwrap().push(a.clone());
                    let say = answer(&a, &me);
                    let mut out = format!(
                        "HTTP/1.1 {} X\r\ncontent-length: {}\r\n",
                        say.code,
                        say.body.len()
                    );
                    for (k, v) in say.head {
                        out += &format!("{k}: {v}\r\n");
                    }
                    let _ = s
                        .write_all(out.as_bytes())
                        .and_then(|_| s.write_all(b"\r\n"))
                        .and_then(|_| s.write_all(&say.body));
                }
            });
        }
    });
    StandIn { base, asked }
}
