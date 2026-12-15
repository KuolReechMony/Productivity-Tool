//! Data from outside (core spec §11–12): the HTTP transport, the three providers
//! (BigBallsData for soccer and F1, Open-Meteo for weather, OMDb for films), the sync jobs and
//! the background worker that runs them.

pub mod bbs;
pub mod call;
pub mod http;
pub mod jobs;
pub mod json;
pub mod omdb;
pub mod openmeteo;
pub mod worker;
