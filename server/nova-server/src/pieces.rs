//! Messages of the control channel that come in pieces (`nova_control.proto`,
//! Piece and "What may overtake what"): the client cuts a large message up
//! so that the player's commands can go between the pieces. One
//! [`Assembler`] per connection puts them together, in the network layer:
//! the core is given whole messages, and a journal holds those.
//!
//! What a peer can make it hold is one unfinished message a lane, each of at
//! most [`framing::MAX_FRAME`] bytes, and only the bytes it has sent.

use nova_proto::control::{client_to_server::Kind, ClientToServer, Piece};
use nova_proto::framing;
use prost::Message as _;

/// The lanes there are.
pub const LANES: usize = 4;

#[derive(Default)]
struct Partial {
    size: usize,
    next: u32,
    data: Vec<u8>,
}

/// The unfinished messages of one connection.
#[derive(Default)]
pub struct Assembler {
    lanes: [Option<Partial>; LANES],
}

impl Assembler {
    /// A message off the wire: itself, if it is whole; the message a piece
    /// completes; or none yet. `Err`, for a piece that is out of place, says
    /// why the connection must close.
    pub fn take(&mut self, msg: ClientToServer) -> Result<Option<ClientToServer>, String> {
        match msg.kind {
            Some(Kind::Piece(piece)) => self.piece(piece),
            kind => Ok(Some(ClientToServer { kind })),
        }
    }

    fn piece(&mut self, p: Piece) -> Result<Option<ClientToServer>, String> {
        let lane = self.lanes.get_mut(p.lane as usize).ok_or_else(|| format!("a piece in lane {} of {LANES}", p.lane))?;
        let size = p.size as usize;
        if size == 0 || size > framing::MAX_FRAME {
            return Err(format!("a piece of a message of {size} bytes (at most {})", framing::MAX_FRAME));
        }
        if p.data.is_empty() {
            return Err("a piece with nothing in it".into());
        }
        if p.index == 0 && lane.is_some() {
            return Err(format!("a new message in lane {} before its last one was whole", p.lane));
        }
        let partial = match lane {
            Some(partial) => partial,
            None if p.index == 0 => lane.insert(Partial { size, ..Partial::default() }),
            None => return Err(format!("piece {} of a message lane {} has not begun", p.index, p.lane)),
        };
        if p.index != partial.next || size != partial.size {
            return Err(format!("piece {} of {size} bytes in lane {}, where piece {} of {} was next", p.index, p.lane, partial.next, partial.size));
        }
        if p.data.len() > partial.size - partial.data.len() {
            return Err(format!("more than the {} bytes a message in lane {} was to have", partial.size, p.lane));
        }
        partial.data.extend_from_slice(&p.data);
        partial.next += 1;
        if partial.data.len() < partial.size {
            return Ok(None);
        }
        let data = lane.take().map(|w| w.data).unwrap_or_default();
        match ClientToServer::decode(data.as_slice()) {
            Ok(ClientToServer { kind: Some(Kind::Piece(_)) }) => Err("a piece within pieces".into()),
            Ok(whole) => Ok(Some(whole)),
            Err(e) => Err(format!("an undecodable message in pieces: {e}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nova_proto::control as cp;

    fn log(text: &str) -> ClientToServer {
        let line = cp::KspLogLine { text: text.into(), ..Default::default() };
        ClientToServer { kind: Some(Kind::KspLog(cp::KspLog { dropped: 0, lines: vec![line] })) }
    }

    fn cut(msg: &ClientToServer, lane: u32, bytes: usize) -> Vec<Piece> {
        let whole = msg.encode_to_vec();
        let piece = |(i, c): (usize, &[u8])| Piece { lane, index: i as u32, size: whole.len() as u32, data: c.to_vec() };
        whole.chunks(bytes).enumerate().map(piece).collect()
    }

    fn take(a: &mut Assembler, p: &Piece) -> Result<Option<ClientToServer>, String> {
        a.take(ClientToServer { kind: Some(Kind::Piece(p.clone())) })
    }

    /// Pieces of any size make the message that was cut, whatever comes
    /// between them: whole messages, and another lane's pieces.
    #[test]
    fn pieces_make_the_message() {
        for bytes in [1, 7, 64, 10_000] {
            let (a, b, between) = (log(&"a".repeat(500)), log(&"b".repeat(300)), log("between"));
            let (pa, pb) = (cut(&a, 3, bytes), cut(&b, 1, bytes));
            let mut asm = Assembler::default();
            let mut got = Vec::new();
            for i in 0..pa.len().max(pb.len()) {
                for p in [pa.get(i), pb.get(i)].into_iter().flatten() {
                    got.extend(take(&mut asm, p).unwrap());
                }
                assert_eq!(asm.take(between.clone()).unwrap(), Some(between.clone()));
            }
            got.sort_by_key(|m| m.encoded_len());
            assert_eq!(got, vec![b, a], "pieces of {bytes}");
            assert!(asm.lanes.iter().all(Option::is_none), "nothing left over");
        }
    }

    /// Every way a piece can be out of place is refused, and none panics.
    #[test]
    fn pieces_out_of_place_are_refused() {
        let p = cut(&log(&"x".repeat(100)), 3, 40);
        assert!(p.len() >= 3);
        let refused = |what: &str, first: &[&Piece], then: Piece| {
            let mut asm = Assembler::default();
            for p in first {
                assert_eq!(take(&mut asm, p).unwrap(), None);
            }
            assert!(take(&mut asm, &then).is_err(), "{what}");
        };
        refused("one missing", &[&p[0]], p[2].clone());
        refused("one twice", &[&p[0], &p[1]], p[1].clone());
        refused("begun in the middle", &[], p[1].clone());
        refused("begun again", &[&p[0]], p[0].clone());
        refused("another size", &[&p[0]], Piece { size: p[1].size + 1, ..p[1].clone() });
        refused("too much", &[&p[0]], Piece { data: vec![0; 1000], ..p[1].clone() });
        refused("an unknown lane", &[], Piece { lane: 4, ..p[0].clone() });
        refused("a lane past any", &[], Piece { lane: u32::MAX, ..p[0].clone() });
        refused("nothing in it", &[], Piece { data: Vec::new(), ..p[0].clone() });
        refused("no size", &[], Piece { size: 0, ..p[0].clone() });
        refused("not a message", &[], Piece { size: 3, data: vec![0xff; 3], ..p[0].clone() });
        let nested = ClientToServer { kind: Some(Kind::Piece(p[0].clone())) };
        refused("a piece within pieces", &[], cut(&nested, 0, 10_000).remove(0));
    }

    /// The limit on a message is the same in pieces as in one frame.
    #[test]
    fn the_limit_holds_in_pieces() {
        let over = Piece { lane: 3, index: 0, size: framing::MAX_FRAME as u32 + 1, data: vec![0] };
        assert!(take(&mut Assembler::default(), &over).is_err());
        let most = Piece { size: framing::MAX_FRAME as u32, ..over };
        let mut asm = Assembler::default();
        assert_eq!(take(&mut asm, &most).unwrap(), None);
        // What is claimed is not set aside: only what came is held.
        assert!(asm.lanes[3].as_ref().unwrap().data.capacity() < 1024);
    }
}
