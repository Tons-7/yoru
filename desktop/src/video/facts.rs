const OVERHANG: f64 = 30.;
const LONGEST: f64 = 100. * 3600.;
const MOST_CHAPTERS: usize = 500;
const MOST_LETTERS: usize = 200;
const MOST_BYTES: usize = 48 << 10;
const CHAPTER_BYTES: usize = 64;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Chapter {
    pub title: String,
    pub start: f64,
    pub end: f64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct FileFacts {
    pub length: f64,
    pub width: u32,
    pub height: u32,
    pub pixel_shape: f64,
    pub transfer: String,
    pub chapters: Vec<Chapter>,
}

fn sane(seconds: f64) -> f64 {
    if seconds.is_finite() { seconds.max(0.) } else { 0. }
}

pub fn length(container: f64, tracks: &[f64]) -> f64 {
    let container = sane(container);
    let longest = tracks.iter().copied().map(sane).fold(0., f64::max);
    let known = tracks.iter().all(|track| sane(*track) > 0.);
    let runs_on = known && longest > 0. && longest < container && container - longest <= OVERHANG;
    let length = if runs_on || container <= 0. || container > LONGEST { longest } else { container };
    if length > LONGEST { 0. } else { length }
}

pub fn chapters(found: Vec<Chapter>, length: f64) -> Vec<Chapter> {
    let known = |seconds: f64| seconds.is_finite() && seconds >= 0.;
    let starts: Vec<f64> = found.iter().map(|chapter| chapter.start).filter(|start| known(*start)).collect();
    let after = |start: f64| starts.iter().copied().filter(|next| *next > start).min_by(f64::total_cmp);
    let mut bytes = 0;
    found
        .into_iter()
        .filter(|chapter| known(chapter.start))
        .filter_map(|chapter| {
            let given = known(chapter.end) && chapter.end > chapter.start && chapter.end <= LONGEST;
            let end = if given { chapter.end } else { after(chapter.start).unwrap_or(length) };
            let title = chapter.title.chars().take(MOST_LETTERS).collect();
            (end > chapter.start && end <= LONGEST).then_some(Chapter { title, end, ..chapter })
        })
        .take(MOST_CHAPTERS)
        .take_while(|chapter| {
            bytes += chapter.title.len() + CHAPTER_BYTES;
            bytes <= MOST_BYTES
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chapter(title: &str, start: f64, end: f64) -> Chapter {
        Chapter { title: title.into(), start, end }
    }

    #[test]
    fn subtitles_that_run_on_do_not_make_the_file_longer() {
        assert_eq!(length(1430., &[1420.5, 1420.2]), 1420.5);
        assert_eq!(length(1451., &[1420.5]), 1451.);
        assert_eq!(length(1420., &[1420.5]), 1420.);
    }

    #[test]
    fn one_track_without_a_length_keeps_the_files_own() {
        assert_eq!(length(1430., &[1420.5, 0.]), 1430.);
        assert_eq!(length(1430., &[f64::NAN, 1420.]), 1430.);
        assert_eq!(length(1430., &[]), 1430.);
    }

    #[test]
    fn a_missing_or_silly_length_falls_back_to_the_tracks() {
        assert_eq!(length(0., &[1420.5, 0.]), 1420.5);
        assert_eq!(length(9e9, &[1420.5]), 1420.5);
        assert_eq!(length(f64::INFINITY, &[1420.5]), 1420.5);
        assert_eq!([length(0., &[]), length(9e9, &[9e9]), length(f64::NAN, &[f64::NAN])], [0.; 3]);
    }

    #[test]
    fn chapters_stay_as_the_file_has_them() {
        let own = vec![chapter("Opening", 60., 150.), chapter("", 150., 900.), chapter("予告", 900., 930.)];
        assert_eq!(chapters(own.clone(), 1420.), own);
        assert_eq!(chapters(Vec::new(), 1420.), Vec::new());
    }

    #[test]
    fn a_chapter_without_an_end_reaches_the_next_one_or_the_end_of_the_file() {
        let made = chapters(vec![chapter("a", 0., -1.), chapter("b", 90., 90.), chapter("c", 180., f64::NAN)], 1420.);
        assert_eq!(made, [chapter("a", 0., 90.), chapter("b", 90., 180.), chapter("c", 180., 1420.)]);
    }

    #[test]
    fn broken_chapters_are_left_out() {
        let broken = [chapter("a", -1., 5.), chapter("b", f64::NAN, 5.), chapter("c", 2000., -1.)];
        assert_eq!(chapters(broken.into(), 1420.), Vec::new());
        assert_eq!(chapters(vec![chapter("late", 5., f64::INFINITY)], 1420.), [chapter("late", 5., 1420.)]);
    }

    #[test]
    fn the_list_is_bounded() {
        let many = |title: &str| (0..9000).map(|at| chapter(title, at as f64, at as f64 + 1.)).collect();
        assert_eq!(chapters(many("part"), 9000.).len(), MOST_CHAPTERS);
        let long = chapters(many(&"長".repeat(5000)), 9000.);
        assert_eq!(long[0].title.chars().count(), MOST_LETTERS);
        assert!(long.len() > 50 && long.iter().map(|one| one.title.len()).sum::<usize>() <= MOST_BYTES);
    }
}
