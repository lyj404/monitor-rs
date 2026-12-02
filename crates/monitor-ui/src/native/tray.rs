use std::collections::HashMap;
use std::sync::mpsc::Sender;

use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::{ObjectPath, OwnedValue, Str, Value};

use super::{NativeError, TrayAction};

pub struct Tray {
    _connection: Connection,
}

impl Tray {
    pub fn new(actions: Sender<TrayAction>) -> Result<Self, NativeError> {
        let service = format!("org.kde.StatusNotifierItem-{}-1", std::process::id());
        let connection = Connection::session()?;
        connection
            .object_server()
            .at("/StatusNotifierItem", StatusItem(actions.clone()))?;
        connection.object_server().at("/MenuBar", Menu(actions))?;
        connection.request_name(service.as_str())?;
        let watcher = Proxy::new(
            &connection,
            "org.kde.StatusNotifierWatcher",
            "/StatusNotifierWatcher",
            "org.kde.StatusNotifierWatcher",
        )?;
        watcher.call::<_, _, ()>("RegisterStatusNotifierItem", &(service,))?;
        Ok(Self {
            _connection: connection,
        })
    }
}

struct StatusItem(Sender<TrayAction>);

#[zbus::interface(name = "org.kde.StatusNotifierItem")]
impl StatusItem {
    fn activate(&self, _x: i32, _y: i32) {
        let _ = self.0.send(TrayAction::ToggleOverlay);
    }

    fn secondary_activate(&self, _x: i32, _y: i32) {
        let _ = self.0.send(TrayAction::OpenSettings);
    }

    fn context_menu(&self, _x: i32, _y: i32) {}

    fn scroll(&self, _delta: i32, _orientation: &str) {}

    #[zbus(property)]
    fn category(&self) -> &str {
        "ApplicationStatus"
    }

    #[zbus(property)]
    fn id(&self) -> &str {
        "monitor-rs"
    }

    #[zbus(property)]
    fn title(&self) -> &str {
        "桌面资源监控"
    }

    #[zbus(property)]
    fn status(&self) -> &str {
        "Active"
    }

    #[zbus(property)]
    fn icon_pixmap(&self) -> Vec<(i32, i32, Vec<u8>)> {
        use crate::logo::{RGBA, SIZE};
        let argb = RGBA
            .chunks_exact(4)
            .flat_map(|pixel| [pixel[3], pixel[0], pixel[1], pixel[2]])
            .collect();
        vec![(SIZE as i32, SIZE as i32, argb)]
    }

    #[zbus(property)]
    fn item_is_menu(&self) -> bool {
        false
    }

    #[zbus(property)]
    fn menu(&self) -> ObjectPath<'static> {
        ObjectPath::from_static_str_unchecked("/MenuBar")
    }
}

const MENU_ITEMS: [(&str, TrayAction); 3] = [
    ("显示／隐藏悬浮窗", TrayAction::ToggleOverlay),
    ("打开设置", TrayAction::OpenSettings),
    ("退出", TrayAction::Quit),
];

type Properties = HashMap<String, OwnedValue>;
type Layout = (i32, Properties, Vec<OwnedValue>);

struct Menu(Sender<TrayAction>);

#[zbus::interface(name = "com.canonical.dbusmenu")]
impl Menu {
    #[zbus(property)]
    fn version(&self) -> u32 {
        4
    }

    #[zbus(property)]
    fn text_direction(&self) -> &str {
        "ltr"
    }

    #[zbus(property)]
    fn status(&self) -> &str {
        "normal"
    }

    #[zbus(property)]
    fn icon_theme_path(&self) -> Vec<&str> {
        vec![]
    }

    #[zbus(out_args("revision", "layout"))]
    fn get_layout(
        &self,
        parent_id: i32,
        recursion_depth: i32,
        property_names: Vec<String>,
    ) -> zbus::fdo::Result<(u32, Layout)> {
        let mut children = Vec::new();
        if parent_id == 0 && recursion_depth != 0 {
            for id in 1..=MENU_ITEMS.len() as i32 {
                children.push(
                    OwnedValue::try_from(Value::from((
                        id,
                        properties(id, &property_names)?,
                        Vec::<OwnedValue>::new(),
                    )))
                    .map_err(|error| zbus::fdo::Error::Failed(error.to_string()))?,
                );
            }
        }
        Ok((
            1,
            (parent_id, properties(parent_id, &property_names)?, children),
        ))
    }

    fn get_group_properties(
        &self,
        ids: Vec<i32>,
        property_names: Vec<String>,
    ) -> Vec<(i32, Properties)> {
        let ids = if ids.is_empty() {
            (0..=MENU_ITEMS.len() as i32).collect()
        } else {
            ids
        };
        ids.into_iter()
            .filter_map(|id| Some((id, properties(id, &property_names).ok()?)))
            .collect()
    }

    fn get_property(&self, id: i32, name: String) -> zbus::fdo::Result<OwnedValue> {
        properties(id, &[])?
            .remove(&name)
            .ok_or_else(|| zbus::fdo::Error::InvalidArgs(name))
    }

    fn event(&self, id: i32, event_id: String, _data: OwnedValue, _timestamp: u32) {
        if event_id == "clicked"
            && let Ok(index) = usize::try_from(id.saturating_sub(1))
            && id > 0
            && let Some((_, action)) = MENU_ITEMS.get(index)
        {
            let _ = self.0.send(*action);
        }
    }

    fn about_to_show(&self, _id: i32) -> bool {
        false
    }
}

fn properties(id: i32, requested: &[String]) -> zbus::fdo::Result<Properties> {
    let (name, value) = if id == 0 {
        ("children-display", "submenu")
    } else {
        let index = usize::try_from(id - 1).ok();
        let (label, _) = index
            .and_then(|index| MENU_ITEMS.get(index))
            .ok_or_else(|| zbus::fdo::Error::InvalidArgs(id.to_string()))?;
        ("label", *label)
    };
    Ok([(name.to_owned(), OwnedValue::from(Str::from(value)))]
        .into_iter()
        .filter(|(key, _)| requested.is_empty() || requested.contains(key))
        .collect())
}
