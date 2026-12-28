use tray_icon::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};

use crate::state::MenuModel;

/// Constrói o menu nativo (Win32) a partir do modelo de apresentação.
pub fn build_native_menu(model: &MenuModel) -> Menu {
    let menu = Menu::new();

    // Cabeçalho: status + temperaturas (itens desabilitados, só informativos).
    for line in &model.header_lines {
        let item = MenuItem::new(line.as_str(), false, None);
        let _ = menu.append(&item);
    }
    let _ = menu.append(&PredefinedMenuItem::separator());

    let profiles_submenu = Submenu::new("Perfis", true);
    if model.profiles.is_empty() {
        let empty = MenuItem::new("Nenhum perfil disponível", false, None);
        let _ = profiles_submenu.append(&empty);
    } else {
        for profile in &model.profiles {
            let item = CheckMenuItem::with_id(
                profile.id.as_str(),
                profile.name.as_str(),
                profile.enabled,
                profile.checked,
                None,
            );
            let _ = profiles_submenu.append(&item);
        }
    }
    let _ = profiles_submenu.append(&PredefinedMenuItem::separator());
    let revert = MenuItem::with_id(
        model.revert.id,
        model.revert.label,
        model.revert.enabled,
        None,
    );
    let _ = profiles_submenu.append(&revert);
    let _ = menu.append(&profiles_submenu);

    let _ = menu.append(&PredefinedMenuItem::separator());
    let reload = MenuItem::with_id(
        model.reload.id,
        model.reload.label,
        model.reload.enabled,
        None,
    );
    let _ = menu.append(&reload);
    let open_config = MenuItem::with_id(
        model.open_config.id,
        model.open_config.label,
        model.open_config.enabled,
        None,
    );
    let _ = menu.append(&open_config);

    let _ = menu.append(&PredefinedMenuItem::separator());
    let quit = MenuItem::with_id(model.quit.id, model.quit.label, model.quit.enabled, None);
    let _ = menu.append(&quit);

    menu
}
