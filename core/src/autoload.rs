//! What tells Unlaunch to start a program once the console has restarted.
//!
//! It is a block at a fixed place in memory, described in the chapter "DSi Autoload on
//! Warmboot" of [GBATEK](https://problemkaputt.de/gbatek.htm).

pub const LEN: usize = 0x400;
/// Where it has to be.
pub const AT: usize = 0x0200_0800;
/// The checksum covers everything from here on.
const FLAGS: usize = 0x10;
/// Letters of 16 bits, with a zero at the end.
const PATH: usize = 0x38;
const PATH_MAX: usize = 0x104;

/// `path` begins with a slash, and only has letters of ASCII.
pub fn block(path: &str) -> Option<[u8; LEN]> {
    const CARD: &[u8] = b"sdmc:";
    if !path.is_ascii() || !path.starts_with('/') || CARD.len() + path.len() >= PATH_MAX {
        return None;
    }
    let mut block = [0; LEN];
    let mut put = |at: usize, bytes: &[u8]| block[at..at + bytes.len()].copy_from_slice(bytes);
    put(0, b"AutoLoadInfo");
    // Of what the checksum covers. No other is accepted.
    put(0x0C, &((LEN - FLAGS) as u16).to_le_bytes());
    // Start the program below. The other flag is for the colors of the screens.
    put(FLAGS, &1u32.to_le_bytes());
    for (i, letter) in CARD.iter().copied().chain(path.bytes()).enumerate() {
        put(PATH + i * 2, &[letter, 0]);
    }
    let sum = crc16(&block[FLAGS..]);
    block[0x0E..0x10].copy_from_slice(&sum.to_le_bytes());
    Some(block)
}

fn crc16(bytes: &[u8]) -> u16 {
    bytes.iter().fold(0xFFFF, |sum, byte| {
        (0..8).fold(sum ^ u16::from(*byte), |sum, _| {
            (sum >> 1) ^ if sum & 1 == 1 { 0xA001 } else { 0 }
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_byte_is_in_its_place() {
        let path = "/_nds/conchiglia/bootstrap.nds";
        let block = block(path).unwrap();
        assert_eq!(&block[..0x0C], b"AutoLoadInfo");
        // The checksum is that of the same block in Conchiglia DSi.
        assert_eq!(block[0x0C..0x10], [0xF0, 0x03, 0xB4, 0xC4]);
        assert_eq!(block[0x10..0x14], [1, 0, 0, 0]);
        assert!(block[0x14..0x38].iter().all(|byte| *byte == 0));
        for (i, letter) in "sdmc:".bytes().chain(path.bytes()).enumerate() {
            assert_eq!(block[0x38 + i * 2..][..2], [letter, 0], "{i}");
        }
    }

    #[test]
    fn refuses_other_paths() {
        assert!(block("a.nds").is_none());
        assert!(block("/Città.nds").is_none());
        let long = |len| ["/", &"a".repeat(len)].concat();
        assert!(block(&long(253)).is_some());
        assert!(block(&long(254)).is_none());
    }
}
