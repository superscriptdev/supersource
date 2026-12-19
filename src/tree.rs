//! The hash of a tree: a node with everything in it. It is the same in two states exactly when the tree reads the same in both, so one
//! comparison says whether a tree changed. `FORMAT.md`, "What a tree's hash is", says what it is of.

use crate::bytes::Writer;
use crate::bytes::sha256::Sha256;
use crate::kinds::Identity;
use crate::source::{Held, Refused};
use crate::{Hash, Id, Payload, Source};
use std::collections::HashMap;

/// The hash of the tree under a node. Refused for a node that is gone, and for one with chunks that are not read yet.
pub fn hash(source: &Source, id: Id) -> Result<Hash, Refused> {
    let order: Vec<Id> = source.walk(id).collect();
    if let Some(&one) = order.iter().chain([&id]).find(|&&one| source.held(one) != Held::Here) {
        let why = if source.held(one) == Held::Gone { "is gone" } else { "is not read yet" };
        return Err(Refused(format!("{one} {why}")));
    }
    let place: HashMap<Id, u64> = order.iter().copied().zip(0..).collect();
    let mut hash = Sha256::new();
    hash.add(b"supersource tree 1");
    let mut w = Writer::new();
    let identity = |w: &mut Writer, one: Identity| {
        w.raw(&one.library.0);
        w.raw(&one.number.to_le_bytes());
    };
    for &id in &order {
        w.bytes.clear();
        identity(&mut w, source.kinds.kind(source.kind(id).unwrap()).identity);
        let payload = source.payload(id);
        w.uvar(payload.len());
        match payload {
            Payload::Small(bytes) => w.raw(bytes),
            Payload::Large(large) => large.chunks().iter().for_each(|chunk| w.raw(&chunk.hash().0)),
        }
        w.uvar(source.references(id).len() as u64);
        for one in source.references(id) {
            identity(&mut w, source.kinds.relation(one.relation).identity);
            match place.get(&one.target) {
                _ if one.target.is_none() => w.u8(0),
                Some(&place) => {
                    w.u8(1);
                    w.uvar(place);
                }
                None => {
                    w.u8(2);
                    w.uvar(one.target.number());
                }
            }
            w.uvar(one.data.len() as u64);
            w.raw(one.data);
        }
        w.uvar(source.children(id).len() as u64);
        hash.add(&w.bytes);
    }
    Ok(Hash(hash.done()))
}
