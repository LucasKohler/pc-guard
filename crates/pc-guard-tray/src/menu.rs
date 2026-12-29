use tray_icon::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};

use crate::state::{MenuEntry, MenuModel, ProfileMenuItem};

const EMPTY_PROFILES_LABEL: &str = "Nenhum perfil disponível";

/// Menu nativo da bandeja mantido vivo e atualizado in-place.
///
/// O `Menu` e os itens fixos são criados uma única vez; `sync` apenas altera
/// texto/habilitado/marcado dos itens existentes. Os itens de perfil só são
/// removidos e recriados dentro do submenu `Perfis` quando a lista de nomes
/// de perfil realmente muda.
pub struct NativeTrayMenu {
    menu: Menu,
    header_status: MenuItem,
    header_temps: MenuItem,
    profiles_submenu: Submenu,
    empty_profiles_item: Option<MenuItem>,
    revert: MenuItem,
    reload: MenuItem,
    open_config: MenuItem,
    discord_status: MenuItem,
    discord_pause: MenuItem,
    discord_record: MenuItem,
    parsec_status: MenuItem,
    quit: MenuItem,
    profile_items: Vec<CheckMenuItem>,
    profile_names: Vec<String>,
}

impl NativeTrayMenu {
    pub fn new(model: &MenuModel) -> Self {
        let menu = Menu::new();

        // Cabeçalho: status + temperaturas (itens desabilitados, só informativos).
        let header_status = MenuItem::new(header_line(model, 0), false, None);
        let header_temps = MenuItem::new(header_line(model, 1), false, None);
        let _ = menu.append(&header_status);
        let _ = menu.append(&header_temps);
        let _ = menu.append(&PredefinedMenuItem::separator());

        let profiles_submenu = Submenu::new("Perfis", true);
        let profiles_separator = PredefinedMenuItem::separator();
        let revert = MenuItem::with_id(
            model.revert.id,
            model.revert.label,
            model.revert.enabled,
            None,
        );
        let _ = profiles_submenu.append(&profiles_separator);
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
        let discord_status = MenuItem::new(model.discord_status.as_str(), false, None);
        let discord_pause = MenuItem::with_id(
            model.discord_pause.id,
            model.discord_pause.label,
            model.discord_pause.enabled,
            None,
        );
        let discord_record = MenuItem::with_id(
            model.discord_record.id,
            model.discord_record.label,
            model.discord_record.enabled,
            None,
        );
        let _ = menu.append(&discord_status);
        let _ = menu.append(&discord_pause);
        let _ = menu.append(&discord_record);

        let _ = menu.append(&PredefinedMenuItem::separator());
        let parsec_status = MenuItem::new(model.parsec_status.as_str(), false, None);
        let _ = menu.append(&parsec_status);

        let _ = menu.append(&PredefinedMenuItem::separator());
        let quit = MenuItem::with_id(model.quit.id, model.quit.label, model.quit.enabled, None);
        let _ = menu.append(&quit);

        let mut native = Self {
            menu,
            header_status,
            header_temps,
            profiles_submenu,
            empty_profiles_item: None,
            revert,
            reload,
            open_config,
            discord_status,
            discord_pause,
            discord_record,
            parsec_status,
            quit,
            profile_items: Vec::new(),
            profile_names: Vec::new(),
        };
        native.rebuild_profiles(&model.profiles);
        native
    }

    pub fn menu(&self) -> &Menu {
        &self.menu
    }

    /// Atualiza o menu existente sem recriar itens fixos nem consumir novos IDs nativos.
    pub fn sync(&mut self, model: &MenuModel) {
        let _ = self.header_status.set_text(header_line(model, 0));
        let _ = self.header_temps.set_text(header_line(model, 1));

        sync_fixed_entry(&self.revert, &model.revert);
        sync_fixed_entry(&self.reload, &model.reload);
        sync_fixed_entry(&self.open_config, &model.open_config);
        let _ = self.discord_status.set_text(model.discord_status.as_str());
        sync_fixed_entry(&self.discord_pause, &model.discord_pause);
        sync_fixed_entry(&self.discord_record, &model.discord_record);
        let _ = self.parsec_status.set_text(model.parsec_status.as_str());
        sync_fixed_entry(&self.quit, &model.quit);

        let names_match = self.profile_names.len() == model.profiles.len()
            && self
                .profile_names
                .iter()
                .zip(model.profiles.iter())
                .all(|(current, profile)| current == &profile.name);

        if names_match {
            for (item, profile) in self.profile_items.iter().zip(model.profiles.iter()) {
                let _ = item.set_text(profile.name.as_str());
                let _ = item.set_enabled(profile.enabled);
                let _ = item.set_checked(profile.checked);
            }
        } else {
            self.rebuild_profiles(&model.profiles);
        }
    }

    fn rebuild_profiles(&mut self, profiles: &[ProfileMenuItem]) {
        for item in self.profile_items.drain(..) {
            let _ = self.profiles_submenu.remove(&item);
        }
        if let Some(empty) = self.empty_profiles_item.take() {
            let _ = self.profiles_submenu.remove(&empty);
        }
        self.profile_names.clear();

        if profiles.is_empty() {
            let empty = MenuItem::new(EMPTY_PROFILES_LABEL, false, None);
            let _ = self.profiles_submenu.prepend(&empty);
            self.empty_profiles_item = Some(empty);
            return;
        }

        let mut items = Vec::with_capacity(profiles.len());
        for profile in profiles {
            items.push(CheckMenuItem::with_id(
                profile.id.as_str(),
                profile.name.as_str(),
                profile.enabled,
                profile.checked,
                None,
            ));
        }
        // `prepend` mantém os perfis antes do separador e de "Reverter perfil anterior".
        for item in items.iter().rev() {
            let _ = self.profiles_submenu.prepend(item);
        }
        self.profile_names = profiles
            .iter()
            .map(|profile| profile.name.clone())
            .collect();
        self.profile_items = items;
    }
}

fn header_line(model: &MenuModel, index: usize) -> &str {
    model
        .header_lines
        .get(index)
        .map(String::as_str)
        .unwrap_or("")
}

fn sync_fixed_entry(item: &MenuItem, entry: &MenuEntry) {
    let _ = item.set_text(entry.label);
    let _ = item.set_enabled(entry.enabled);
}
