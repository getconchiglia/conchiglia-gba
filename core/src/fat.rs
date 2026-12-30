//! Finds files on a card formatted as FAT16 or FAT32, and tells where their sectors are.
//!
//! While a game runs, only those sectors are read and written: nothing that describes the
//! files changes any more. The one thing that is created is a save that does not exist yet.

use crate::ipc::{Run, SECTOR};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The card did not answer.
    Card,
    /// Not FAT16 or FAT32.
    Format,
    /// Large cards are sold with this.
    ExFat,
    NotFound,
    /// The file is in more pieces than there is room for.
    Fragmented,
    Full,
    /// What describes the files makes no sense.
    Damaged,
}

pub type Result<T> = core::result::Result<T, Error>;

/// The lengths are multiples of a sector.
pub trait Disk {
    fn read(&mut self, sector: u32, into: &mut [u8]) -> Result<()>;
    fn write(&mut self, sector: u32, from: &[u8]) -> Result<()>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct File {
    pub len: u32,
    pub is_folder: bool,
    cluster: u32,
    /// Where it is described.
    sector: u32,
    offset: usize,
}

pub struct Volume<D> {
    disk: D,
    is_fat32: bool,
    /// Sectors in a cluster.
    cluster_len: u32,
    fat: u32,
    fat_len: u32,
    fat_count: u32,
    /// Only for FAT16, where the first folder has a place of its own.
    root: u32,
    root_len: u32,
    root_cluster: u32,
    data: u32,
    /// One more than the last one.
    clusters: u32,
    /// Tells how much is free, only for FAT32.
    info: u32,
    /// The sector that was read last.
    held: u32,
    buffer: [u8; SECTOR],
}

const NONE: u32 = u32::MAX;
const ENTRY: usize = 32;
const FOLDER: u8 = 0x10;
const LABEL: u8 = 0x08;
const LONG: u8 = 0x0F;
const DELETED: u8 = 0xE5;
/// Where the letters are in a piece of a long name.
const LETTERS: [usize; 13] = [1, 3, 5, 7, 9, 14, 16, 18, 20, 22, 24, 28, 30];
const NAME_MAX: usize = 255;

fn half(bytes: &[u8], at: usize) -> u32 {
    u32::from(u16::from_le_bytes([bytes[at], bytes[at + 1]]))
}

fn word(bytes: &[u8], at: usize) -> u32 {
    half(bytes, at) | half(bytes, at + 2) << 16
}

/// Where a list of sectors goes on.
#[derive(Clone, Copy)]
enum Walk {
    /// So many sectors from here.
    Fixed(u32, u32),
    /// This sector of this cluster.
    Chain(u32, u32),
}

impl<D: Disk> Volume<D> {
    pub fn mount(mut disk: D) -> Result<Self> {
        let mut buffer = [0; SECTOR];
        disk.read(0, &mut buffer)?;
        let mut start = 0;
        if !is_boot(&buffer) {
            if &buffer[3..11] == b"EXFAT   " {
                return Err(Error::ExFat);
            }
            if half(&buffer, 510) != 0xAA55 {
                return Err(Error::Format);
            }
            // A table of four parts.
            let parts = [0x1BE, 0x1CE, 0x1DE, 0x1EE].map(|at| {
                let kind = buffer[at + 4];
                (kind, word(&buffer, at + 8))
            });
            let known = parts
                .iter()
                .find(|(kind, _)| matches!(kind, 1 | 4 | 6 | 7 | 0x0B | 0x0C | 0x0E));
            start = known.ok_or(Error::Format)?.1;
            disk.read(start, &mut buffer)?;
            if &buffer[3..11] == b"EXFAT   " {
                return Err(Error::ExFat);
            }
            if !is_boot(&buffer) {
                return Err(Error::Format);
            }
        }
        let cluster_len = u32::from(buffer[13]);
        let reserved = half(&buffer, 14);
        let fat_count = u32::from(buffer[16]);
        let root_len = (half(&buffer, 17) * ENTRY as u32).div_ceil(SECTOR as u32);
        let or_word = |short: u32, at| if short != 0 { short } else { word(&buffer, at) };
        let total = or_word(half(&buffer, 19), 32);
        let fat_len = or_word(half(&buffer, 22), 36);
        let fat = start + reserved;
        let root = fat + fat_count * fat_len;
        let data = root + root_len;
        let count = total.saturating_sub(data - start) / cluster_len;
        if count < 4085 {
            // FAT12 is only for disks smaller than any card.
            return Err(Error::Format);
        }
        let is_fat32 = count >= 65525;
        let entries = fat_len * SECTOR as u32 / if is_fat32 { 4 } else { 2 };
        Ok(Self {
            disk,
            is_fat32,
            cluster_len,
            fat,
            fat_len,
            fat_count,
            root,
            root_len,
            root_cluster: if is_fat32 { word(&buffer, 44) } else { 0 },
            data,
            clusters: (count + 2).min(entries),
            info: if is_fat32 {
                start + half(&buffer, 48)
            } else {
                0
            },
            held: NONE,
            buffer,
        })
    }

    fn hold(&mut self, sector: u32) -> Result<()> {
        if self.held != sector {
            self.held = NONE;
            self.disk.read(sector, &mut self.buffer)?;
            self.held = sector;
        }
        Ok(())
    }

    fn write_held(&mut self) -> Result<()> {
        self.disk.write(self.held, &self.buffer)
    }

    /// Where the entry of a cluster is in the table.
    fn link(&self, cluster: u32) -> (u32, usize) {
        let at = cluster * if self.is_fat32 { 4 } else { 2 };
        (self.fat + at / SECTOR as u32, at as usize % SECTOR)
    }

    /// The cluster after this one. `None` if it is the last.
    fn next(&mut self, cluster: u32) -> Result<Option<u32>> {
        let next = self.entry(cluster)?;
        let end = if self.is_fat32 { 0x0FFF_FFF8 } else { 0xFFF8 };
        match next {
            _ if next >= end => Ok(None),
            2.. if next < self.clusters => Ok(Some(next)),
            _ => Err(Error::Damaged),
        }
    }

    fn entry(&mut self, cluster: u32) -> Result<u32> {
        if !(2..self.clusters).contains(&cluster) {
            return Err(Error::Damaged);
        }
        let (sector, at) = self.link(cluster);
        self.hold(sector)?;
        Ok(if self.is_fat32 {
            word(&self.buffer, at) & 0x0FFF_FFFF
        } else {
            half(&self.buffer, at)
        })
    }

    fn sector_of(&self, cluster: u32) -> u32 {
        self.data + (cluster - 2) * self.cluster_len
    }

    fn walk(&self, folder: Option<File>) -> Walk {
        match folder.map_or(self.root_cluster, |folder| folder.cluster) {
            0 if self.is_fat32 => Walk::Chain(self.root_cluster, 0),
            0 => Walk::Fixed(self.root, self.root_len),
            cluster => Walk::Chain(cluster, 0),
        }
    }

    /// The next sector of a folder.
    fn step(&mut self, walk: &mut Walk) -> Result<Option<u32>> {
        match *walk {
            Walk::Fixed(_, 0) => Ok(None),
            Walk::Fixed(sector, left) => {
                *walk = Walk::Fixed(sector + 1, left - 1);
                Ok(Some(sector))
            }
            Walk::Chain(mut cluster, mut at) => {
                if at == self.cluster_len {
                    match self.next(cluster)? {
                        Some(next) => (cluster, at) = (next, 0),
                        None => return Ok(None),
                    }
                }
                if !(2..self.clusters).contains(&cluster) {
                    return Err(Error::Damaged);
                }
                *walk = Walk::Chain(cluster, at + 1);
                Ok(Some(self.sector_of(cluster) + at))
            }
        }
    }

    /// The parts of the path are separated by slashes. As on every such card, capital and
    /// small letters are the same.
    pub fn find(&mut self, path: &str) -> Result<File> {
        let mut found = None;
        for part in path.split('/').filter(|part| !part.is_empty()) {
            if found.is_some_and(|file: File| !file.is_folder) {
                return Err(Error::NotFound);
            }
            found = Some(self.look(found, part)?);
        }
        found.ok_or(Error::NotFound)
    }

    fn look(&mut self, folder: Option<File>, name: &str) -> Result<File> {
        let mut walk = self.walk(folder);
        let mut long = LongName::default();
        // A folder has at most 65536 entries, so this ends even if its clusters are in a ring.
        for _ in 0..65536 / (SECTOR / ENTRY) {
            let Some(sector) = self.step(&mut walk)? else {
                break;
            };
            self.hold(sector)?;
            for (i, entry) in self.buffer.as_chunks::<ENTRY>().0.iter().enumerate() {
                match (entry[0], entry[11]) {
                    (0, _) => return Err(Error::NotFound),
                    (DELETED, _) => long.forget(),
                    (_, LONG) => long.add(entry),
                    (_, kind) => {
                        let is_it = long.is(name, entry) || is_short(name, entry);
                        long.forget();
                        if is_it && kind & LABEL == 0 {
                            return Ok(File {
                                len: word(entry, 28),
                                is_folder: kind & FOLDER != 0,
                                cluster: half(entry, 26)
                                    | if self.is_fat32 {
                                        half(entry, 20) << 16
                                    } else {
                                        0
                                    },
                                sector,
                                offset: i * ENTRY,
                            });
                        }
                    }
                }
            }
        }
        Err(Error::NotFound)
    }

    /// Where the sectors of a file are. Returns how many runs there are.
    pub fn runs(&mut self, file: &File, runs: &mut [Run]) -> Result<usize> {
        let clusters = file.len.div_ceil(SECTOR as u32).div_ceil(self.cluster_len);
        let (mut count, mut cluster, mut last) = (0, file.cluster, NONE);
        for i in 0..clusters {
            if i > 0 {
                cluster = self.next(cluster)?.ok_or(Error::Damaged)?;
            }
            if !(2..self.clusters).contains(&cluster) {
                return Err(Error::Damaged);
            }
            if last == NONE || cluster != last + 1 {
                *runs.get_mut(count).ok_or(Error::Fragmented)? = Run {
                    from: i * self.cluster_len,
                    at: self.sector_of(cluster),
                };
                count += 1;
            }
            last = cluster;
        }
        Ok(count)
    }

    /// Reads the beginning of a small file. Returns how long it is.
    pub fn read(&mut self, file: &File, into: &mut [u8]) -> Result<usize> {
        let len = into.len().min(file.len as usize);
        let mut runs = [Run::default(); 32];
        let count = self.runs(file, &mut runs)?;
        for (i, piece) in into[..len].chunks_mut(SECTOR).enumerate() {
            let at = crate::ipc::locate(&runs[..count], i as u32).ok_or(Error::Damaged)?;
            self.hold(at)?;
            piece.copy_from_slice(&self.buffer[..piece.len()]);
        }
        Ok(len)
    }

    /// Makes a file at least this long, and creates it if it is not there. What is added is
    /// what an unused memory contains.
    ///
    /// Whatever moment this is interrupted, nothing that was there before is lost: the worst is
    /// some room that nobody uses.
    pub fn lengthen(&mut self, path: &str, len: u32) -> Result<File> {
        let file = match self.find(path) {
            Ok(file) if file.is_folder => return Err(Error::NotFound),
            Ok(file) if file.len >= len => return Ok(file),
            Ok(file) => file,
            Err(Error::NotFound) => self.create(path)?,
            Err(error) => return Err(error),
        };
        let bytes = self.cluster_len * SECTOR as u32;
        // The unused end of the last sector and of the last cluster.
        let here = file.len.div_ceil(bytes);
        let mut last = file.cluster;
        for _ in 1..here {
            last = self.next(last)?.ok_or(Error::Damaged)?;
        }
        let end = file.len as usize % SECTOR;
        let mut sector = file.len / SECTOR as u32;
        if end != 0 {
            let at = self.sector_of(last) + sector % self.cluster_len;
            self.hold(at)?;
            self.buffer[end..].fill(0xFF);
            self.write_held()?;
            sector += 1;
        }
        if here > 0 {
            for i in sector..here * self.cluster_len {
                self.fill(self.sector_of(last) + i % self.cluster_len, 0xFF)?;
            }
        }
        let wanted = len.div_ceil(bytes) - here;
        let first = if wanted > 0 {
            let first = self.allocate(wanted, 0xFF)?;
            if here > 0 {
                self.set_entry(last, first)?;
            }
            first
        } else {
            0
        };
        self.hold(file.sector)?;
        let entry = &mut self.buffer[file.offset..file.offset + ENTRY];
        let cluster = if here > 0 { file.cluster } else { first };
        entry[26..28].copy_from_slice(&(cluster as u16).to_le_bytes());
        if self.is_fat32 {
            entry[20..22].copy_from_slice(&((cluster >> 16) as u16).to_le_bytes());
        }
        entry[28..32].copy_from_slice(&len.to_le_bytes());
        self.write_held()?;
        Ok(File {
            len,
            cluster,
            ..file
        })
    }

    fn fill(&mut self, sector: u32, value: u8) -> Result<()> {
        self.held = NONE;
        self.buffer.fill(value);
        self.held = sector;
        self.write_held()
    }

    fn set_entry(&mut self, cluster: u32, value: u32) -> Result<()> {
        let (sector, at) = self.link(cluster);
        self.hold(sector)?;
        if self.is_fat32 {
            let value = word(&self.buffer, at) & 0xF000_0000 | value & 0x0FFF_FFFF;
            self.buffer[at..at + 4].copy_from_slice(&value.to_le_bytes());
        } else {
            self.buffer[at..at + 2].copy_from_slice(&(value as u16).to_le_bytes());
        }
        // Every copy of the table.
        for copy in 0..self.fat_count {
            self.disk
                .write(sector + copy * self.fat_len, &self.buffer)?;
        }
        Ok(())
    }

    /// Takes free clusters, next to each other if possible, and links them. Returns the first.
    fn allocate(&mut self, count: u32, value: u8) -> Result<u32> {
        let (mut start, mut len) = (0, 0);
        // Where the card says that there is room, since a large one takes long to look through.
        let hint = self.hint()?;
        for from in [hint, 2] {
            let mut free = 0;
            len = 0;
            for cluster in from..self.clusters {
                if self.entry(cluster)? != 0 {
                    len = 0;
                    continue;
                }
                free += 1;
                if len == 0 {
                    start = cluster;
                }
                len += 1;
                if len == count {
                    break;
                }
            }
            if len == count {
                break;
            }
            if from == 2 && free < count {
                return Err(Error::Full);
            }
        }
        // From the last to the first, so that a cluster is only linked to what is complete.
        let mut next = 0x0FFF_FFFF;
        if len == count {
            for cluster in (start..start + count).rev() {
                self.take(cluster, next, value)?;
                next = cluster;
            }
        } else {
            let mut left = count;
            for cluster in (2..self.clusters).rev() {
                if left > 0 && self.entry(cluster)? == 0 {
                    self.take(cluster, next, value)?;
                    next = cluster;
                    left -= 1;
                }
            }
        }
        self.note_taken(count)?;
        Ok(next)
    }

    fn hint(&mut self) -> Result<u32> {
        if self.info == 0 {
            return Ok(2);
        }
        self.hold(self.info)?;
        let hint = word(&self.buffer, 492);
        let is_known = word(&self.buffer, 484) == 0x6141_7272;
        Ok(if is_known && (2..self.clusters).contains(&hint) {
            hint
        } else {
            2
        })
    }

    fn take(&mut self, cluster: u32, next: u32, value: u8) -> Result<()> {
        for i in 0..self.cluster_len {
            self.fill(self.sector_of(cluster) + i, value)?;
        }
        self.set_entry(cluster, next)
    }

    /// The card notes how much is free.
    fn note_taken(&mut self, count: u32) -> Result<()> {
        if self.info == 0 {
            return Ok(());
        }
        self.hold(self.info)?;
        let is_known =
            word(&self.buffer, 0) == 0x4161_5252 && word(&self.buffer, 484) == 0x6141_7272;
        let free = word(&self.buffer, 488);
        // It may also say that it does not know.
        if is_known && free <= self.clusters && free >= count {
            self.buffer[488..492].copy_from_slice(&(free - count).to_le_bytes());
            self.write_held()?;
        }
        Ok(())
    }

    /// An empty file. Its folder has to be there.
    fn create(&mut self, path: &str) -> Result<File> {
        let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
        let folder = if folder.split('/').all(str::is_empty) {
            None
        } else {
            Some(self.find(folder)?)
        };
        if folder.is_some_and(|folder| !folder.is_folder) || name.is_empty() {
            return Err(Error::NotFound);
        }
        let mut letters = [0xFFFF; NAME_MAX + 14];
        let mut len = 0;
        for letter in name.encode_utf16() {
            if len == NAME_MAX {
                return Err(Error::NotFound);
            }
            letters[len] = letter;
            len += 1;
        }
        // Always a long name too: what the short one does not tell is of no interest.
        let pieces = len.div_ceil(LETTERS.len());
        if len % LETTERS.len() != 0 {
            letters[len] = 0;
        }
        let short = self.free_short(folder, name)?;
        let sum = short
            .iter()
            .fold(0_u8, |sum, byte| sum.rotate_right(1).wrapping_add(*byte));
        let place = self.free_entries(folder, pieces + 1)?;
        // The last one makes the others count, so it is written at the end if they are apart.
        let mut at = (place.0, place.1);
        let mut last = at;
        for i in 0..=pieces {
            let mut entry = [0; ENTRY];
            if i < pieces {
                let number = pieces - i;
                entry[0] = number as u8 | if i == 0 { 0x40 } else { 0 };
                entry[11] = LONG;
                entry[13] = sum;
                let from = (number - 1) * LETTERS.len();
                for (letter, at) in letters[from..].iter().zip(LETTERS) {
                    entry[at..at + 2].copy_from_slice(&letter.to_le_bytes());
                }
            } else {
                entry[..11].copy_from_slice(&short);
                entry[11] = 0x20;
                // The first of January 1980, since zero is not a date.
                for at in [16, 18, 24] {
                    entry[at] = 0x21;
                }
            }
            let sector = self.nth(folder, at.0)?.ok_or(Error::Damaged)?;
            self.hold(sector)?;
            self.buffer[at.1..at.1 + ENTRY].copy_from_slice(&entry);
            self.write_held()?;
            last = (sector, at.1);
            at.1 += ENTRY;
            if at.1 == SECTOR {
                at = (at.0 + 1, 0);
            }
        }
        Ok(File {
            len: 0,
            is_folder: false,
            cluster: 0,
            sector: last.0,
            offset: last.1,
        })
    }

    fn nth(&mut self, folder: Option<File>, n: u32) -> Result<Option<u32>> {
        let mut walk = self.walk(folder);
        for _ in 0..n {
            if self.step(&mut walk)?.is_none() {
                return Ok(None);
            }
        }
        self.step(&mut walk)
    }

    /// So many entries one after the other: the sector of the folder, and the place in it.
    fn free_entries(&mut self, folder: Option<File>, count: usize) -> Result<(u32, usize)> {
        let mut walk = self.walk(folder);
        let (mut first, mut free, mut n) = ((0, 0), 0, 0);
        let mut is_end = false;
        let mut last_cluster = 0;
        while n < (65536 / (SECTOR / ENTRY)) as u32 {
            let Some(sector) = self.step(&mut walk)? else {
                // One more cluster, which a folder on FAT16 cannot have if it is the first.
                if last_cluster == 0 {
                    return Err(Error::Full);
                }
                let more = self.allocate(1, 0)?;
                self.set_entry(last_cluster, more)?;
                walk = Walk::Chain(more, 0);
                continue;
            };
            if let Walk::Chain(cluster, _) = walk {
                last_cluster = cluster;
            }
            self.hold(sector)?;
            for i in 0..SECTOR / ENTRY {
                let start = self.buffer[i * ENTRY];
                // Nothing after the end counts, whatever it is.
                if is_end && start != 0 {
                    self.buffer[i * ENTRY] = 0;
                    self.write_held()?;
                }
                is_end |= start == 0;
                if is_end || start == DELETED {
                    if free == 0 {
                        first = (n, i * ENTRY);
                    }
                    free += 1;
                } else {
                    free = 0;
                }
                // One more than needed, which stays the end.
                if free > count || free == count && !is_end {
                    return Ok(first);
                }
            }
            n += 1;
        }
        Err(Error::Full)
    }

    /// A short name that nobody has, such as `GAME~1.SAV`.
    fn free_short(&mut self, folder: Option<File>, name: &str) -> Result<[u8; 11]> {
        let (stem, extension) = name.rsplit_once('.').unwrap_or((name, ""));
        let plain = |text: &str, into: &mut [u8]| {
            let letters = text.bytes().filter(u8::is_ascii_alphanumeric);
            let mut len = 0;
            for (place, letter) in into.iter_mut().zip(letters) {
                *place = letter.to_ascii_uppercase();
                len += 1;
            }
            len
        };
        let mut short = [b' '; 11];
        plain(extension, &mut short[8..]);
        let stem_len = plain(stem, &mut short[..6]);
        for number in 1..=999_999_u32 {
            let mut digits = [0; 7];
            let mut at = digits.len();
            let mut rest = number;
            while rest > 0 {
                at -= 1;
                digits[at] = b'0' + (rest % 10) as u8;
                rest /= 10;
            }
            at -= 1;
            digits[at] = b'~';
            let digits = &digits[at..];
            let mut tried = short;
            let start = stem_len.min(8 - digits.len());
            tried[start..8].fill(b' ');
            tried[start..start + digits.len()].copy_from_slice(digits);
            if !self.has_short(folder, &tried)? {
                return Ok(tried);
            }
        }
        Err(Error::Full)
    }

    fn has_short(&mut self, folder: Option<File>, short: &[u8; 11]) -> Result<bool> {
        let mut walk = self.walk(folder);
        while let Some(sector) = self.step(&mut walk)? {
            self.hold(sector)?;
            for entry in self.buffer.as_chunks::<ENTRY>().0 {
                if entry[0] == 0 {
                    return Ok(false);
                }
                if entry[0] != DELETED && entry[11] != LONG && entry[..11] == *short {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    pub fn disk(&mut self) -> &mut D {
        // Whoever uses it may change what is held.
        self.held = NONE;
        &mut self.disk
    }
}

fn is_boot(sector: &[u8; SECTOR]) -> bool {
    matches!(sector[0], 0xEB | 0xE9)
        && half(sector, 510) == 0xAA55
        && half(sector, 11) == SECTOR as u32
        && sector[13].is_power_of_two()
        && half(sector, 14) != 0
        && matches!(sector[16], 1 | 2)
}

/// A name in pieces, from the last to the first.
struct LongName {
    letters: [u16; NAME_MAX + 6],
    /// The piece that has to come next, and the checksum that all have.
    left: usize,
    len: usize,
    sum: u8,
    is_whole: bool,
}

impl Default for LongName {
    fn default() -> Self {
        Self {
            letters: [0; NAME_MAX + 6],
            left: 0,
            len: 0,
            sum: 0,
            is_whole: false,
        }
    }
}

impl LongName {
    fn forget(&mut self) {
        (self.left, self.is_whole) = (0, false);
    }

    fn add(&mut self, entry: &[u8; ENTRY]) {
        let number = usize::from(entry[0] & 0x1F);
        let size = LETTERS.len();
        if entry[0] & 0x40 != 0 && (1..=20).contains(&number) {
            (self.left, self.sum, self.is_whole) = (number, entry[13], false);
            self.len = number * size;
        } else if number == 0 || number + 1 != self.left || entry[13] != self.sum {
            return self.forget();
        } else {
            self.left = number;
        }
        for (i, at) in LETTERS.into_iter().enumerate() {
            let letter = half(entry, at) as u16;
            let place = (number - 1) * size + i;
            if letter == 0 {
                self.len = self.len.min(place);
            }
            if let Some(to) = self.letters.get_mut(place) {
                *to = letter;
            }
        }
        self.is_whole = number == 1;
    }

    fn is(&self, name: &str, entry: &[u8; ENTRY]) -> bool {
        let sum = entry[..11]
            .iter()
            .fold(0_u8, |sum, byte| sum.rotate_right(1).wrapping_add(*byte));
        if !self.is_whole || sum != self.sum || self.len > NAME_MAX {
            return false;
        }
        let letters = char::decode_utf16(self.letters[..self.len].iter().copied());
        let letters = letters.map(|letter| letter.unwrap_or(char::REPLACEMENT_CHARACTER));
        letters
            .flat_map(char::to_lowercase)
            .eq(name.chars().flat_map(char::to_lowercase))
    }
}

/// Whether this is the name in the entry itself, such as `CITT~1.GBA`.
fn is_short(name: &str, entry: &[u8; ENTRY]) -> bool {
    let part = |from: usize, to: usize| {
        let bytes = &entry[from..to];
        let len = bytes.iter().rposition(|b| *b != b' ').map_or(0, |i| i + 1);
        &entry[from..from + len]
    };
    let (stem, extension) = (part(0, 8), part(8, 11));
    let dot: &[u8] = if extension.is_empty() { b"" } else { b"." };
    let whole = stem.iter().chain(dot).chain(extension);
    name.len() == stem.len() + dot.len() + extension.len()
        && name
            .bytes()
            .zip(whole)
            .all(|(a, b)| a.eq_ignore_ascii_case(b))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    /// A card in memory, which stops working after some writes.
    struct Card {
        bytes: Vec<u8>,
        writes_left: usize,
    }

    impl Disk for &mut Card {
        fn read(&mut self, sector: u32, into: &mut [u8]) -> Result<()> {
            let at = sector as usize * SECTOR;
            into.copy_from_slice(self.bytes.get(at..at + into.len()).ok_or(Error::Card)?);
            Ok(())
        }
        fn write(&mut self, sector: u32, from: &[u8]) -> Result<()> {
            if self.writes_left == 0 {
                return Err(Error::Card);
            }
            self.writes_left -= 1;
            let at = sector as usize * SECTOR;
            self.bytes[at..at + from.len()].copy_from_slice(from);
            Ok(())
        }
    }

    /// A small formatter. `cluster` is in sectors.
    fn format(is_fat32: bool, cluster: u8, with_table: bool) -> Card {
        let clusters = if is_fat32 { 66_000 } else { 5_000_u32 };
        let width = if is_fat32 { 4 } else { 2 };
        let fat_len = ((clusters + 2) * width).div_ceil(512);
        let reserved = if is_fat32 { 32 } else { 1 };
        let root_len = if is_fat32 { 0 } else { 2 };
        let total = reserved + 2 * fat_len + root_len + clusters * u32::from(cluster);
        let start = if with_table { 63 } else { 0 };
        let mut bytes = vec![0; (start + total) as usize * SECTOR];
        if with_table {
            bytes[0x1BE + 4] = if is_fat32 { 0x0C } else { 6 };
            bytes[0x1BE + 8..][..4].copy_from_slice(&start.to_le_bytes());
            bytes[0x1BE + 12..][..4].copy_from_slice(&total.to_le_bytes());
            bytes[510..512].copy_from_slice(&[0x55, 0xAA]);
        }
        let volume = &mut bytes[start as usize * SECTOR..];
        let mut put = |at: usize, value: &[u8]| volume[at..at + value.len()].copy_from_slice(value);
        put(0, &[0xEB, 0x3C, 0x90]);
        put(3, b"MSWIN4.1");
        put(11, &512_u16.to_le_bytes());
        put(13, &[cluster]);
        put(14, &(reserved as u16).to_le_bytes());
        put(16, &[2]);
        put(17, &(root_len as u16 * 16).to_le_bytes());
        put(21, &[0xF8]);
        put(24, &[63, 0, 255, 0]);
        put(28, &start.to_le_bytes());
        put(32, &total.to_le_bytes());
        put(510, &[0x55, 0xAA]);
        let fat = reserved as usize * SECTOR;
        let copy = fat_len as usize * SECTOR;
        if is_fat32 {
            put(36, &fat_len.to_le_bytes());
            put(44, &2_u32.to_le_bytes());
            put(48, &1_u16.to_le_bytes());
            put(50, &6_u16.to_le_bytes());
            put(66, &[0x29]);
            put(71, b"NO NAME    FAT32   ");
            put(512, &0x4161_5252_u32.to_le_bytes());
            put(512 + 484, &0x6141_7272_u32.to_le_bytes());
            put(512 + 488, &(clusters - 1).to_le_bytes());
            put(512 + 492, &3_u32.to_le_bytes());
            put(512 + 510, &[0x55, 0xAA]);
            for at in [fat, fat + copy] {
                put(at, &0x0FFF_FFF8_u32.to_le_bytes());
                put(at + 4, &0x0FFF_FFFF_u32.to_le_bytes());
                put(at + 8, &0x0FFF_FFFF_u32.to_le_bytes());
            }
        } else {
            put(22, &(fat_len as u16).to_le_bytes());
            put(38, &[0x29]);
            put(43, b"NO NAME    FAT16   ");
            for at in [fat, fat + copy] {
                put(at, &[0xF8, 0xFF, 0xFF, 0xFF]);
            }
        }
        Card {
            bytes,
            writes_left: usize::MAX,
        }
    }

    fn every_kind(test: impl Fn(Card)) {
        for (is_fat32, cluster) in [(false, 1), (false, 8), (true, 1), (true, 4)] {
            for with_table in [false, true] {
                test(format(is_fat32, cluster, with_table));
            }
        }
    }

    /// All of a file.
    fn content(card: &mut Card, path: &str) -> Result<Vec<u8>> {
        let mut volume = Volume::mount(card)?;
        let file = volume.find(path)?;
        let mut runs = [Run::default(); 64];
        let count = volume.runs(&file, &mut runs)?;
        let mut bytes = Vec::new();
        for i in 0..file.len.div_ceil(512) {
            let mut sector = [0; SECTOR];
            let at = crate::ipc::locate(&runs[..count], i).unwrap();
            volume.disk().read(at, &mut sector)?;
            bytes.extend(sector);
        }
        bytes.truncate(file.len as usize);
        Ok(bytes)
    }

    /// Asks the computer whether the card is in order, where it has a program for that.
    fn is_in_order(card: &Card) {
        let fsck = "/sbin/fsck_msdos";
        if card.bytes[0] != 0xEB || !std::path::Path::new(fsck).exists() {
            return;
        }
        static NUMBER: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = NUMBER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("gba-core-{}-{n}.img", std::process::id()));
        std::fs::write(&path, &card.bytes).unwrap();
        let answer = Command::new(fsck).arg("-n").arg(&path).output().unwrap();
        std::fs::remove_file(&path).unwrap();
        let text = String::from_utf8_lossy(&answer.stdout).into_owned();
        assert!(answer.status.success() && !text.contains('?'), "{text}");
    }

    #[test]
    fn creates_and_finds() {
        every_kind(|mut card| {
            let names = [
                "Game (Europe).sav",
                "/Città d'acqua è bella.SAV",
                "a",
                "/b.sav",
            ];
            for (i, name) in names.iter().enumerate() {
                let len = [512, 131_072, 1, 8192][i];
                let mut volume = Volume::mount(&mut card).unwrap();
                assert_eq!(volume.find(name), Err(Error::NotFound));
                assert_eq!(volume.lengthen(name, len).unwrap().len, len);
                assert_eq!(volume.find(name).unwrap().len, len);
                assert_eq!(content(&mut card, name).unwrap(), vec![0xFF; len as usize]);
            }
            let mut volume = Volume::mount(&mut card).unwrap();
            for name in [
                "game (europe).SAV",
                "GAMEEU~1.SAV",
                "CITTÀ D'ACQUA È BELLA.sav",
            ] {
                assert!(volume.find(name).is_ok(), "{name}");
            }
            assert_eq!(volume.find("Game (Europe).gba"), Err(Error::NotFound));
            assert_eq!(volume.find("a/b.sav"), Err(Error::NotFound));
            assert_eq!(volume.lengthen("no/b.sav", 1), Err(Error::NotFound));
            is_in_order(&card);
        });
    }

    #[test]
    fn many_files_need_more_folder() {
        for cluster in [1, 4] {
            let mut card = format(true, cluster, false);
            for i in 0..90 {
                let mut volume = Volume::mount(&mut card).unwrap();
                let name = format!("A rather long name, number {i}.sav");
                volume.lengthen(&name, 512).unwrap();
            }
            let mut volume = Volume::mount(&mut card).unwrap();
            for i in 0..90 {
                let name = format!("a rather long name, number {i}.sav");
                assert_eq!(volume.find(&name).unwrap().len, 512);
            }
            assert!(volume.find("ARATH~90.SAV").is_ok());
            is_in_order(&card);
        }
        // The first folder of FAT16 has room for 32 entries here.
        let mut card = format(false, 1, false);
        let mut volume = Volume::mount(&mut card).unwrap();
        let results: Vec<_> = (0..12)
            .map(|i| {
                volume
                    .lengthen(&format!("Long enough {i}.sav"), 512)
                    .is_ok()
            })
            .collect();
        assert!(results[..10].iter().all(|is_ok| *is_ok) && !results[11]);
        is_in_order(&card);
    }

    #[test]
    fn lengthening_keeps_what_is_there() {
        every_kind(|mut card| {
            for (from, to) in [
                (100, 512),
                (512, 8192),
                (0, 512),
                (5000, 5001),
                (700, 65536),
            ] {
                let name = format!("{from}.sav");
                let mut volume = Volume::mount(&mut card).unwrap();
                volume.lengthen(&name, from).unwrap();
                // Its content.
                let file = volume.find(&name).unwrap();
                let mut runs = [Run::default(); 64];
                let count = volume.runs(&file, &mut runs).unwrap();
                for i in 0..from.div_ceil(512) {
                    let at = crate::ipc::locate(&runs[..count], i).unwrap();
                    volume.disk().write(at, &[7; SECTOR]).unwrap();
                }
                volume.lengthen(&name, to).unwrap();
                let bytes = content(&mut card, &name).unwrap();
                assert_eq!(bytes.len(), to as usize);
                assert!(bytes[..from as usize].iter().all(|b| *b == 7));
                assert!(bytes[from as usize..].iter().all(|b| *b == 0xFF));
                // It does not get shorter.
                let mut volume = Volume::mount(&mut card).unwrap();
                assert_eq!(volume.lengthen(&name, 1).unwrap().len, to);
            }
            is_in_order(&card);
        });
    }

    #[test]
    fn an_interruption_loses_nothing() {
        for (is_fat32, cluster) in [(false, 1), (true, 4)] {
            let mut card = format(is_fat32, cluster, true);
            let mut volume = Volume::mount(&mut card).unwrap();
            volume.lengthen("Other.sav", 3000).unwrap();
            volume.lengthen("Mine.sav", 700).unwrap();
            let before = content(&mut card, "Mine.sav").unwrap();
            for writes in 0.. {
                let mut copy = Card {
                    bytes: card.bytes.clone(),
                    writes_left: writes,
                };
                let mut volume = Volume::mount(&mut copy).unwrap();
                let is_done = volume.lengthen("Mine.sav", 8192).is_ok()
                    && volume.lengthen("New one.sav", 512).is_ok();
                copy.writes_left = usize::MAX;
                let mine = content(&mut copy, "Mine.sav").unwrap();
                assert_eq!(mine[..700], before[..]);
                assert_eq!(content(&mut copy, "Other.sav").unwrap().len(), 3000);
                // It can be done again.
                let mut volume = Volume::mount(&mut copy).unwrap();
                volume.lengthen("New one.sav", 512).unwrap();
                volume.lengthen("Mine.sav", 8192).unwrap();
                assert_eq!(content(&mut copy, "New one.sav").unwrap(), [0xFF; 512]);
                if is_done {
                    break;
                }
            }
        }
    }

    #[test]
    fn files_in_pieces() {
        let mut card = format(false, 1, false);
        let mut volume = Volume::mount(&mut card).unwrap();
        // Two files that grow in turn.
        for i in 1..=5 {
            volume.lengthen("a.sav", i * 512).unwrap();
            volume.lengthen("b.sav", i * 512).unwrap();
        }
        let file = volume.find("a.sav").unwrap();
        let mut runs = [Run::default(); 8];
        assert_eq!(volume.runs(&file, &mut runs), Ok(5));
        let far = runs[4].at - runs[0].at;
        assert_eq!((runs[0].from, runs[4].from, far), (0, 4, 8));
        assert_eq!(volume.runs(&file, &mut runs[..4]), Err(Error::Fragmented));
        let mut start = [0; 700];
        assert_eq!(volume.read(&file, &mut start), Ok(700));
        assert_eq!(start, [0xFF; 700]);
        is_in_order(&card);
    }

    #[test]
    fn a_full_card() {
        let mut card = format(false, 1, false);
        let mut volume = Volume::mount(&mut card).unwrap();
        volume.lengthen("a.sav", 4_990 * 512).unwrap();
        assert_eq!(volume.lengthen("b.sav", 8192), Err(Error::Full));
        assert_eq!(volume.lengthen("b.sav", 5120).unwrap().len, 5120);
        assert_eq!(volume.lengthen("c.sav", 1), Err(Error::Full));
        is_in_order(&card);
    }

    #[test]
    fn tells_what_is_wrong() {
        let refused = |change: &dyn Fn(&mut [u8])| {
            let mut card = format(true, 1, false);
            change(&mut card.bytes);
            Volume::mount(&mut card).err()
        };
        assert_eq!(refused(&|_| ()), None);
        assert_eq!(refused(&|b| b[..512].fill(0)), Some(Error::Format));
        let ex = |b: &mut [u8]| b[3..11].copy_from_slice(b"EXFAT   ");
        assert_eq!(refused(&|b| (b[11], b[13]) = (0, 0)), Some(Error::Format));
        assert_eq!(
            refused(&|b| {
                b[11..64].fill(0);
                ex(b);
            }),
            Some(Error::ExFat)
        );
        // A ring of clusters, and one that is not there.
        let mut card = format(false, 1, false);
        Volume::mount(&mut card)
            .unwrap()
            .lengthen("a", 2048)
            .unwrap();
        card.bytes[512 + 6..512 + 8].copy_from_slice(&[0xF0, 0x7F]);
        assert_eq!(content(&mut card, "a"), Err(Error::Damaged));
    }
}
