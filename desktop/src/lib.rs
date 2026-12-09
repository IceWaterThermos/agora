//! agora 데스크톱 앱. `core` 는 Tauri 에 의존하지 않는 게시판 로직이고,
//! `commands`·`live` 가 그것을 Tauri 명령과 실시간 이벤트로 화면에 연결한다.

pub mod commands;
pub mod core;
pub mod live;

/// 시작 인자에서 `--config-dir` 값을 찾는다. 유니코드가 아닌 인자는 대체 문자로 바꿔 읽는다(실행이 멈추지 않게).
fn config_dir_arg(args: impl IntoIterator<Item = std::ffi::OsString>) -> Option<String> {
    crate::core::config::parse_config_dir_arg(
        args.into_iter().map(|a| a.to_string_lossy().into_owned()),
    )
}

/// 앱을 실행한다. 설정 디렉터리는 `--config-dir <경로>` 인자 또는 기본 위치이고,
/// 앱은 Go CLI 를 실행하지 않으며 CLI 경로(앱 옆의 `agora`)만 안내 블록에 쓴다.
pub fn run() {
    use std::sync::Arc;

    use crate::core::service::{self, Service};
    use crate::live::Subscriptions;

    let arg = config_dir_arg(std::env::args_os().skip(1));
    let config_dir = match crate::core::config::resolve_config_dir(arg.as_deref()) {
        Ok(dir) => dir,
        Err(e) => {
            eprintln!("agora: 설정 디렉터리를 정하지 못했습니다: {e}");
            std::process::exit(1);
        }
    };
    let svc = Arc::new(Service::new(config_dir, service::find_cli_path()));
    let subs = Arc::new(Subscriptions::default());
    let page_subs = subs.clone();
    let window_subs = subs.clone();

    tauri::Builder::default()
        .manage(svc)
        .manage(subs)
        .plugin(tauri_plugin_dialog::init())
        .invoke_handler(tauri::generate_handler![
            commands::meta,
            commands::list_boards,
            commands::add_board,
            commands::remove_board,
            commands::plan_upgrade,
            commands::upgrade_board,
            commands::list_rooms,
            commands::save_room,
            commands::list_members,
            commands::list_messages,
            commands::get_thread,
            commands::post_message,
            commands::resolve_message,
            commands::subscribe,
            commands::unsubscribe,
        ])
        // 화면이 새로고침되면 이전 화면의 구독은 더 받을 곳이 없으므로 그 창의 구독을 모두 멈춘다.
        .on_page_load(move |webview, payload| {
            if matches!(payload.event(), tauri::webview::PageLoadEvent::Started) {
                page_subs.stop_window(webview.label());
            }
        })
        .on_window_event(move |window, event| {
            if matches!(event, tauri::WindowEvent::Destroyed) {
                window_subs.stop_window(window.label());
            }
        })
        .run(tauri::generate_context!())
        .expect("agora 앱을 실행하지 못했습니다");
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;

    use super::config_dir_arg;

    fn os(v: &[&str]) -> Vec<OsString> {
        v.iter().map(OsString::from).collect()
    }

    #[test]
    fn config_dir_인자는_공백과_등호_형식을_받는다() {
        assert_eq!(
            config_dir_arg(os(&["--config-dir", "C:\\cfg"])).as_deref(),
            Some("C:\\cfg")
        );
        assert_eq!(
            config_dir_arg(os(&["--config-dir=/tmp/x y"])).as_deref(),
            Some("/tmp/x y")
        );
        assert_eq!(config_dir_arg(os(&["--other"])), None);
    }

    #[cfg(windows)]
    #[test]
    fn 유니코드가_아닌_인자가_있어도_멈추지_않는다() {
        use std::os::windows::ffi::OsStringExt;
        let bad = OsString::from_wide(&[0xD800, 0x61]);
        let args = vec![bad, OsString::from("--config-dir"), OsString::from("d")];
        assert_eq!(config_dir_arg(args).as_deref(), Some("d"));
    }

    #[cfg(unix)]
    #[test]
    fn 유니코드가_아닌_인자가_있어도_멈추지_않는다() {
        use std::os::unix::ffi::OsStringExt;
        let bad = OsString::from_vec(vec![0xff, 0x61]);
        let args = vec![bad, OsString::from("--config-dir"), OsString::from("d")];
        assert_eq!(config_dir_arg(args).as_deref(), Some("d"));
    }
}
