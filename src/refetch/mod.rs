mod domain;
mod upstream;

pub use domain::{Evidence, Release, Score, Source, calculate};
pub use upstream::{Search, SearchClient, SearchError, SearchRelease};
