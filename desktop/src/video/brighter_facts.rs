#[cfg_attr(any(feature = "cross", not(windows)), allow(dead_code))]
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Status {
    #[default]
    Off,
    Starting,
    On,
    Not(String),
}
