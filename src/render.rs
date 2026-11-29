use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, OnceLock};

use mod_api::{BlockEntityDrawContext, MobRender, PlayerRender};

use crate::identity;

const COLUMNS: usize = 10;
const ROWS: usize = 16;
const CELLS: usize = COLUMNS * ROWS;
const PATTERN_CAPACITY: usize = 256;
const TEXTURE_WIDTH: usize = 64;
const TEXTURE_HEIGHT: usize = 64;
const ALPHA_CUTOFF: u8 = 8;
const WHITE_SPRITE: &str = "horizon/white";
const WHITE_UV: [f32; 4] = [0.0, 0.0, 16.0, 16.0];
const CAPE_Z: f32 = 2.0 / 16.0;

static LOCAL_UUID: Mutex<Option<u128>> = Mutex::new(None);
static PATTERNS: OnceLock<Mutex<PatternCache>> = OnceLock::new();

#[derive(Clone, Copy)]
struct Pattern {
    outer: [Option<u32>; CELLS],
    inner: [Option<u32>; CELLS],
    left: [Option<u32>; ROWS],
    right: [Option<u32>; ROWS],
    top: [Option<u32>; COLUMNS],
    bottom: [Option<u32>; COLUMNS],
}

struct PatternCache {
    patterns: HashMap<String, Arc<Pattern>>,
    order: VecDeque<String>,
}

impl PatternCache {
    fn new() -> Self {
        Self {
            patterns: HashMap::new(),
            order: VecDeque::new(),
        }
    }

    fn insert(&mut self, hash: &str, pattern: Arc<Pattern>) -> Arc<Pattern> {
        if let Some(existing) = self.patterns.get(hash) {
            return existing.clone();
        }
        while self.order.len() >= PATTERN_CAPACITY {
            if let Some(oldest) = self.order.pop_front() {
                self.patterns.remove(&oldest);
            } else {
                break;
            }
        }
        self.patterns.insert(hash.to_owned(), pattern.clone());
        self.order.push_back(hash.to_owned());
        pattern
    }
}

impl Pattern {
    fn from_rgba(rgba: &[u8]) -> Self {
        let mut pattern = Self {
            outer: [None; CELLS],
            inner: [None; CELLS],
            left: [None; ROWS],
            right: [None; ROWS],
            top: [None; COLUMNS],
            bottom: [None; COLUMNS],
        };
        if rgba.len() < TEXTURE_WIDTH * TEXTURE_HEIGHT * 4 {
            return pattern;
        }
        for row in 0..ROWS {
            for column in 0..COLUMNS {
                let cell = row * COLUMNS + column;
                pattern.outer[cell] = sample(rgba, 1 + column, 1 + row);
                pattern.inner[cell] = sample(rgba, 12 + column, 1 + row);
            }
            pattern.left[row] = sample(rgba, 0, 1 + row);
            pattern.right[row] = sample(rgba, 11, 1 + row);
        }
        for column in 0..COLUMNS {
            pattern.top[column] = sample(rgba, 1 + column, 0);
            pattern.bottom[column] = sample(rgba, 11 + column, 0);
        }
        pattern
    }
}

fn sample(rgba: &[u8], x: usize, y: usize) -> Option<u32> {
    let at = (y * TEXTURE_WIDTH + x) * 4;
    if rgba[at + 3] < ALPHA_CUTOFF {
        return None;
    }
    Some((u32::from(rgba[at]) << 16) | (u32::from(rgba[at + 1]) << 8) | u32::from(rgba[at + 2]))
}

pub fn set_local_uuid(uuid: Option<u128>) {
    *LOCAL_UUID
        .lock()
        .unwrap_or_else(|poison| poison.into_inner()) = uuid;
}

pub fn has_pattern(hash: &str) -> bool {
    PATTERNS.get().is_some_and(|cache| {
        cache
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .patterns
            .contains_key(hash)
    })
}

fn pattern_for(hash: &str) -> Option<Arc<Pattern>> {
    if let Some(cache) = PATTERNS.get() {
        let cached = cache
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .patterns
            .get(hash)
            .cloned();
        if cached.is_some() {
            return cached;
        }
    }
    let pattern = Arc::new(Pattern::from_rgba(&crate::texture(hash)?));
    let cache = PATTERNS.get_or_init(|| Mutex::new(PatternCache::new()));
    Some(
        cache
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .insert(hash, pattern),
    )
}

pub fn draw(player: &MobRender<'_>, who: &PlayerRender<'_>, draw: &mut dyn BlockEntityDrawContext) {
    let uuid = if who.local {
        local_uuid().unwrap_or_else(|| identity::offline_uuid(who.name))
    } else {
        if !crate::remote_names_allowed() {
            return;
        }
        identity::offline_uuid(who.name)
    };
    let Some(cape) = crate::cape_for(uuid, who.name, who.local) else {
        return;
    };
    let Some(pattern) = pattern_for(cape.hash.as_ref()) else {
        return;
    };
    draw_cape(player, &pattern, draw);
}

fn local_uuid() -> Option<u128> {
    *LOCAL_UUID
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
}

fn draw_cape(player: &MobRender<'_>, pattern: &Pattern, draw: &mut dyn BlockEntityDrawContext) {
    draw.push();
    draw.scale([0.9375, 0.9375, 0.9375]);
    draw.scale([1.0, -1.0, -1.0]);
    draw.translate([0.0, -1.501, 0.0]);
    draw.translate([0.0, 0.0, CAPE_Z]);
    draw.rotate_about([0.0, 1.0, 0.0], 180.0, [0.0; 3]);
    draw.rotate_about([1.0, 0.0, 0.0], -cape_angle(player).to_degrees(), [0.0; 3]);

    for row in 0..ROWS {
        for column in 0..COLUMNS {
            let cell = row * COLUMNS + column;
            if let Some(color) = pattern.outer[cell] {
                draw.quad(WHITE_SPRITE, outer_corners(column, row), WHITE_UV, color);
            }
            if let Some(color) = pattern.inner[cell] {
                draw.quad(WHITE_SPRITE, inner_corners(column, row), WHITE_UV, color);
            }
        }
        if let Some(color) = pattern.left[row] {
            draw.quad(WHITE_SPRITE, left_corners(row), WHITE_UV, color);
        }
        if let Some(color) = pattern.right[row] {
            draw.quad(WHITE_SPRITE, right_corners(row), WHITE_UV, color);
        }
    }
    for column in 0..COLUMNS {
        if let Some(color) = pattern.top[column] {
            draw.quad(WHITE_SPRITE, top_corners(column), WHITE_UV, color);
        }
        if let Some(color) = pattern.bottom[column] {
            draw.quad(WHITE_SPRITE, bottom_corners(column), WHITE_UV, color);
        }
    }
    draw.pop();
}

fn outer_corners(column: usize, row: usize) -> [[f32; 3]; 4] {
    let y0 = row as f32 / 16.0;
    let y1 = (row + 1) as f32 / 16.0;
    let x0 = (-5.0 + column as f32) / 16.0;
    let x1 = x0 + 1.0 / 16.0;
    let z = -1.0 / 16.0;
    [[x0, y0, z], [x0, y1, z], [x1, y1, z], [x1, y0, z]]
}

fn inner_corners(column: usize, row: usize) -> [[f32; 3]; 4] {
    let y0 = row as f32 / 16.0;
    let y1 = (row + 1) as f32 / 16.0;
    let x1 = (5.0 - column as f32) / 16.0;
    let x0 = x1 - 1.0 / 16.0;
    [[x1, y0, 0.0], [x1, y1, 0.0], [x0, y1, 0.0], [x0, y0, 0.0]]
}

fn left_corners(row: usize) -> [[f32; 3]; 4] {
    let y0 = row as f32 / 16.0;
    let y1 = (row + 1) as f32 / 16.0;
    let x = -5.0 / 16.0;
    [
        [x, y0, 0.0],
        [x, y1, 0.0],
        [x, y1, -1.0 / 16.0],
        [x, y0, -1.0 / 16.0],
    ]
}

fn right_corners(row: usize) -> [[f32; 3]; 4] {
    let y0 = row as f32 / 16.0;
    let y1 = (row + 1) as f32 / 16.0;
    let x = 5.0 / 16.0;
    [
        [x, y0, -1.0 / 16.0],
        [x, y1, -1.0 / 16.0],
        [x, y1, 0.0],
        [x, y0, 0.0],
    ]
}

fn top_corners(column: usize) -> [[f32; 3]; 4] {
    let x0 = (-5.0 + column as f32) / 16.0;
    let x1 = x0 + 1.0 / 16.0;
    let z0 = -1.0 / 16.0;
    [[x1, 0.0, z0], [x1, 0.0, 0.0], [x0, 0.0, 0.0], [x0, 0.0, z0]]
}

fn bottom_corners(column: usize) -> [[f32; 3]; 4] {
    let x0 = (-5.0 + column as f32) / 16.0;
    let x1 = x0 + 1.0 / 16.0;
    let z0 = -1.0 / 16.0;
    [[x0, 1.0, z0], [x0, 1.0, 0.0], [x1, 1.0, 0.0], [x1, 1.0, z0]]
}

fn cape_angle(player: &MobRender<'_>) -> f32 {
    let flap = (player.age * 0.7).sin() * (1.2 + player.walk_speed * 2.0);
    let mut degrees = 6.0 + player.walk_speed * 12.0 + flap;
    if !player.on_ground {
        degrees += 6.0;
    }
    degrees.to_radians()
}

#[cfg(test)]
mod tests {
    use super::{
        Pattern, bottom_corners, inner_corners, left_corners, outer_corners, right_corners, sample,
        top_corners,
    };

    #[test]
    fn pattern_samples_every_face() {
        let mut rgba = vec![0; 64 * 64 * 4];
        let mut pixel = |x: usize, y: usize, color: [u8; 4]| {
            let at = (y * 64 + x) * 4;
            rgba[at..at + 4].copy_from_slice(&color);
        };
        pixel(1, 1, [10, 20, 30, 255]);
        pixel(12, 1, [40, 50, 60, 255]);
        pixel(10, 16, [70, 80, 90, 255]);
        pixel(21, 16, [1, 2, 3, 255]);
        pixel(0, 1, [4, 5, 6, 255]);
        pixel(11, 1, [7, 8, 9, 255]);
        pixel(1, 0, [11, 12, 13, 255]);
        pixel(11, 0, [14, 15, 16, 255]);
        let pattern = Pattern::from_rgba(&rgba);
        assert_eq!(pattern.outer[0], Some(0x000A_141E));
        assert_eq!(pattern.inner[0], Some(0x0028_323C));
        assert_eq!(pattern.outer[159], Some(0x0046_505A));
        assert_eq!(pattern.inner[159], Some(0x0001_0203));
        assert_eq!(pattern.left[0], Some(0x0004_0506));
        assert_eq!(pattern.right[0], Some(0x0007_0809));
        assert_eq!(pattern.top[0], Some(0x000B_0C0D));
        assert_eq!(pattern.bottom[0], Some(0x000E_0F10));
    }

    #[test]
    fn a_padded_cape_is_sampled() {
        let mut rgba = vec![0; 64 * 64 * 4];
        let at = (64 + 1) * 4;
        rgba[at..at + 4].copy_from_slice(&[10, 20, 30, 255]);
        let pattern = Pattern::from_rgba(&rgba);
        assert_eq!(pattern.outer[0], Some(0x000A_141E));
    }

    #[test]
    fn transparent_cells_are_skipped() {
        let rgba = vec![0; 64 * 64 * 4];
        assert_eq!(sample(&rgba, 1, 1), None);
        let pattern = Pattern::from_rgba(&rgba);
        assert!(pattern.outer.iter().all(Option::is_none));
        assert!(pattern.inner.iter().all(Option::is_none));
        assert!(pattern.left.iter().all(Option::is_none));
        assert!(pattern.right.iter().all(Option::is_none));
        assert!(pattern.top.iter().all(Option::is_none));
        assert!(pattern.bottom.iter().all(Option::is_none));
    }

    #[test]
    fn outer_face_keeps_texture_on_the_left() {
        let points = outer_corners(0, 0);
        assert_eq!(points[0], [-5.0 / 16.0, 0.0, -1.0 / 16.0]);
        assert_eq!(points[1], [-5.0 / 16.0, 1.0 / 16.0, -1.0 / 16.0]);
        assert_eq!(points[2], [-4.0 / 16.0, 1.0 / 16.0, -1.0 / 16.0]);
        assert_eq!(points[3], [-4.0 / 16.0, 0.0, -1.0 / 16.0]);
    }

    #[test]
    fn inner_face_mirrors_the_texture() {
        let points = inner_corners(0, 0);
        assert_eq!(points[0], [5.0 / 16.0, 0.0, 0.0]);
        assert_eq!(points[1], [5.0 / 16.0, 1.0 / 16.0, 0.0]);
        assert_eq!(points[2], [4.0 / 16.0, 1.0 / 16.0, 0.0]);
        assert_eq!(points[3], [4.0 / 16.0, 0.0, 0.0]);
    }

    #[test]
    fn side_corners_span_the_thickness() {
        let left = left_corners(0);
        assert_eq!(left[0], [-5.0 / 16.0, 0.0, 0.0]);
        assert_eq!(left[2], [-5.0 / 16.0, 1.0 / 16.0, -1.0 / 16.0]);
        let right = right_corners(0);
        assert_eq!(right[0], [5.0 / 16.0, 0.0, -1.0 / 16.0]);
        assert_eq!(right[2], [5.0 / 16.0, 1.0 / 16.0, 0.0]);
    }

    #[test]
    fn top_and_bottom_close_the_box() {
        let top = top_corners(0);
        assert_eq!(top[0], [-4.0 / 16.0, 0.0, -1.0 / 16.0]);
        assert_eq!(top[2], [-5.0 / 16.0, 0.0, 0.0]);
        let bottom = bottom_corners(9);
        assert_eq!(bottom[0], [4.0 / 16.0, 1.0, -1.0 / 16.0]);
        assert_eq!(bottom[2], [5.0 / 16.0, 1.0, 0.0]);
    }
}
