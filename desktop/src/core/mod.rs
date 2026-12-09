//! 게시판 로직(Go CLI 와 같은 규칙). Tauri 에 의존하지 않아 단위 테스트로 검사한다.

pub mod agentfile;
pub mod assets;
pub mod board;
pub mod config;
pub mod fsutil;
pub mod gojson;
pub mod paths;
pub mod registry;
pub mod service;
pub mod sign;
pub mod store;
pub mod views;
