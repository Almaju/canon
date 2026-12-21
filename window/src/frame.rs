//! What `canon` and `canon-window` say to each other over the window's
//! stdin and stdout: a request or a response, numbered so answers can
//! come back in any order. One line `id\thead\thead\theaders\tlength`,
//! a `name\tvalue` line per header, then the body's bytes.

use std::io::{BufRead, Write};

pub struct Frame {
    pub body: Vec<u8>,
    pub head: [String; 2],
    pub headers: Vec<(String, String)>,
    pub id: u64,
}

impl Frame {
    /// The next frame, or `None` once the other side has hung up.
    pub fn read(from: &mut impl BufRead) -> Option<Frame> {
        let mut line = String::new();
        from.read_line(&mut line).ok().filter(|n| *n > 0)?;
        let mut fields = line.trim_end_matches('\n').split('\t');
        let id = fields.next()?.parse().ok()?;
        let head = [fields.next()?.to_string(), fields.next()?.to_string()];
        let count: usize = fields.next()?.parse().ok()?;
        let length: usize = fields.next()?.parse().ok()?;
        let mut headers = Vec::with_capacity(count);
        for _ in 0..count {
            line.clear();
            from.read_line(&mut line).ok()?;
            let (name, value) = line.trim_end_matches('\n').split_once('\t')?;
            headers.push((name.to_string(), value.to_string()));
        }
        let mut body = vec![0; length];
        from.read_exact(&mut body).ok()?;
        Some(Frame {
            body,
            head,
            headers,
            id,
        })
    }

    pub fn write(&self, to: &mut impl Write) -> std::io::Result<()> {
        let [a, b] = &self.head;
        let mut out = format!(
            "{}\t{a}\t{b}\t{}\t{}\n",
            self.id,
            self.headers.len(),
            self.body.len()
        )
        .into_bytes();
        for (name, value) in &self.headers {
            out.extend(format!("{name}\t{value}\n").bytes());
        }
        out.extend(&self.body);
        to.write_all(&out)?;
        to.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::Frame;

    #[test]
    fn frames_read_back_as_written_one_after_another() {
        let ask = Frame {
            body: b"a\tb\nc".to_vec(),
            head: ["POST".into(), "canon://localhost/todos?x=1".into()],
            headers: vec![("accept".into(), "text/html, */*".into())],
            id: 7,
        };
        let answer = Frame {
            body: Vec::new(),
            head: ["404".into(), String::new()],
            headers: Vec::new(),
            id: 8,
        };
        let mut wire = Vec::new();
        ask.write(&mut wire).unwrap();
        answer.write(&mut wire).unwrap();
        let mut wire = wire.as_slice();
        let read = Frame::read(&mut wire).unwrap();
        assert_eq!(
            (read.id, read.head, read.headers, read.body),
            (ask.id, ask.head, ask.headers, ask.body)
        );
        let read = Frame::read(&mut wire).unwrap();
        assert_eq!(
            (read.id, read.head, read.body),
            (answer.id, answer.head, answer.body)
        );
        assert!(Frame::read(&mut wire).is_none());
    }
}
