pub mod components {
    pub struct Label(pub String);
    pub struct SpriteLoading {
        pub filename: String,
    }
    #[derive(Clone)]
    pub enum Clicked {
        Inhabit,
        LoadScene { filename: String },
    }
} // mod components
