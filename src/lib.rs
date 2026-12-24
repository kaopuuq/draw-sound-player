pub fn app_name() -> &'static str {
    "draw-sound-player"
}

#[cfg(test)]
mod tests {
    use super::app_name;

    #[test]
    fn app_name_is_non_empty() {
        assert_eq!(app_name(), "draw-sound-player");
    }
}
