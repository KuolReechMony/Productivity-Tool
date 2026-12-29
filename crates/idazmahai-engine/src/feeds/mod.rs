//! Data from outside: the HTTP transport, the providers (BigBallsData for soccer and F1, Jolpica
//! for F1 points, Open-Meteo for weather, OMDb for films and TMDB for their trailers), the sync jobs and
//! the background worker that runs them.

pub mod bbs;
pub mod call;
pub mod http;
pub mod images;
pub mod jobs;
pub mod jolpica;
pub mod json;
pub mod omdb;
pub mod openmeteo;
pub mod tmdb;
pub mod worker;
