#[derive(Clone, Debug, Default, PartialEq)]
pub struct Piece {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub color: [u8; 4],
    pub cover: Vec<u8>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Picture {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub canvas: (u32, u32),
    pub pixels: Vec<u8>,
}
