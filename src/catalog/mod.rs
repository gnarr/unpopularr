pub mod adapters;
mod application;
mod domain;
mod popularity;
mod ports;
mod reclaim;
pub(crate) use reclaim::adjusted_reclaim;

pub use application::CatalogService;
pub use domain::{
    ArtistAlbumDetail, ArtistAlbumFile, ArtistDetails, ArtistDetailsSources, ArtistInstanceDetail,
    ArtistSource, CatalogPlayback, CatalogSources, ContentItem, DailyPlayback, InstanceReference,
    ItemPlayback, MovieDetails, MovieDetailsSources, MovieInstanceDetail, MovieSource,
    PlaybackMetrics, PlaybackUserId, SeriesDetails, SeriesDetailsSources, SeriesEpisodeDetail,
    SeriesEpisodeFile, SeriesEpisodePlayback, SeriesInstanceDetail, SeriesSeasonDetail,
    SeriesSeasonFiles, SeriesSource, UserPlayback, aggregate, aggregate_artist, aggregate_movie,
    aggregate_series,
};
pub use ports::CatalogRepository;
