#[path = "../art.rs"]
mod art;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use std::{cell::RefCell, rc::Rc};

slint::slint! {
    import { Button, StandardListView, LineEdit, Slider, TabWidget } from "std-widgets.slint";
    export component Stress inherits Window {
        title: "Strata Slint Lab · UI Stress";
        preferred-width: 1050px;
        preferred-height: 660px;
        in property <[StandardListViewItem]> mods;
        property <string> selection;
        property <bool> descending;
        property <float> zoom: 1;
        property <length> pan-x;
        property <length> pan-y;
        callback refresh(string, bool);
        callback toggle(int, bool);
        callback gallery(int);
        in property <image> photo;
        property <int> photo-index;
        VerticalLayout {
            padding: 14px; spacing: 10px;
            Text { text: "Slint framework stress test"; font-size: 24px; }
            TabWidget {
                Tab {
                    title: "Mods";
                    VerticalLayout {
                        spacing: 8px;
                        HorizontalLayout {
                            filter := LineEdit {
                                placeholder-text: "Search 800 sample mods";
                                edited => { root.refresh(self.text, descending); }
                            }
                            Button {
                                text: descending ? "Sort A–Z" : "Sort Z–A";
                                clicked => { descending = !descending; root.refresh(filter.text, descending); }
                                accessible-description: "Reverse mod sort order";
                            }
                            Button {
                                text: "Toggle selected";
                                clicked => { if list.current-item >= 0 { root.toggle(list.current-item, descending); } }
                            }
                        }
                        HorizontalLayout {
                            spacing: 16px;
                            list := StandardListView {
                                model: mods;
                                min-width: 450px;
                                current-item-changed(i) => { if i >= 0 && i < mods.length { selection = mods[i].text; } }
                            }
                            VerticalLayout {
                                min-width: 220px; spacing: 8px;
                                Text { text: "Details"; font-size: 18px; }
                                Text { text: selection == "" ? "Select a mod" : selection; wrap: word-wrap; vertical-stretch: 1; }
                            }
                        }
                    }
                }
                Tab {
                    title: "Dependencies and history";
                    VerticalLayout {
                        spacing: 10px;
                        HorizontalLayout {
                            Text { text: "Zoom"; }
                            Slider { minimum: 0.5; maximum: 2; value <=> root.zoom; }
                            Button { text: "Reset canvas"; clicked => { root.pan-x = 0px; root.pan-y = 0px; root.zoom = 1; } }
                        }
                        Rectangle {
                            clip: true; background: #131519; vertical-stretch: 1;
                            TouchArea {
                                property <length> prev-x;
                                property <length> prev-y;
                                pointer-event(e) => { if e.kind == PointerEventKind.down { self.prev-x = self.mouse-x; self.prev-y = self.mouse-y; } }
                                moved => {
                                    if self.pressed { root.pan-x += self.mouse-x - self.prev-x; root.pan-y += self.mouse-y - self.prev-y; self.prev-x = self.mouse-x; self.prev-y = self.mouse-y; }
                                }
                                scroll-event(e) => { root.zoom = clamp(0.5, root.zoom + e.delta-y / 1000px, 2); accept }
                            }
                            Rectangle {
                                x: 26px + root.pan-x; y: 28px + root.pan-y;
                                width: 650px * root.zoom; height: 340px * root.zoom;
                                Path {
                                    width: parent.width; height: parent.height;
                                    viewbox-x: 0; viewbox-y: 0; viewbox-width: 650; viewbox-height: 340;
                                    stroke: #8e9dc5; stroke-width: 2px;
                                    commands: "M 135 82 C 220 82 180 32 288 32 M 135 82 C 232 82 188 132 288 132 M 390 132 C 505 132 446 82 510 82 M 90 253 L 570 253 M 195 253 C 255 253 238 306 315 306 L 448 306";
                                }
                                for name[i] in ["Renderer","Fabric API","Texture pack","Shared library","Snapshot 01","Snapshot 02","Snapshot 03","Experiment"]: Rectangle {
                                    x: (i == 0 ? 35px : i <= 2 ? 288px : i == 3 ? 510px : i == 4 ? 35px : i == 5 ? 140px : i == 6 ? 500px : 325px) * root.zoom;
                                    y: (i == 0 || i == 3 ? 64px : i == 1 ? 14px : i == 2 ? 114px : i == 7 ? 288px : 235px) * root.zoom;
                                    width: 104px * root.zoom; height: 36px * root.zoom;
                                    background: root.selection == name ? #4865a0 : #333d52; border-radius: 5px;
                                    animate background { duration: 180ms; }
                                    Text { text: name; color: #ffffff; horizontal-alignment: center; vertical-alignment: center; font-size: 12px * root.zoom; }
                                    TouchArea { clicked => { root.selection = name; } }
                                }
                            }
                        }
                        Text { text: "Selection  " + root.selection; }
                    }
                }
                Tab {
                    title: "Gallery";
                    VerticalLayout {
                        Image { source: photo; image-fit: contain; vertical-stretch: 1; }
                        Button { text: "Next thumbnail"; clicked => { photo-index = Math.mod(photo-index + 1, 3); root.gallery(photo-index); } }
                    }
                }
            }
        }
    }
}

fn main() -> Result<(), slint::PlatformError> {
    let app = Stress::new()?;
    let all: Vec<_> = (0..800)
        .map(|i| {
            format!(
                "{} {:03}",
                [
                    "Fabric mod",
                    "World tool",
                    "Resource library",
                    "Performance mod"
                ][i % 4],
                i
            )
        })
        .collect();
    let state = Rc::new(RefCell::new((
        String::new(),
        Vec::<usize>::new(),
        std::collections::BTreeSet::<usize>::new(),
    )));
    let update = {
        let weak = app.as_weak();
        let state = state.clone();
        move |search: SharedString, desc: bool| {
            let Some(a) = weak.upgrade() else { return };
            let mut state = state.borrow_mut();
            state.0 = search.to_string();
            state.1 = (0..all.len())
                .filter(|&i| all[i].to_lowercase().contains(&search.to_lowercase()))
                .collect();
            state.1.sort_unstable_by(|&a, &b| all[a].cmp(&all[b]));
            if desc {
                state.1.reverse();
            }
            a.set_mods(ModelRc::from(Rc::new(VecModel::from(
                state
                    .1
                    .iter()
                    .map(|i| {
                        SharedString::from(format!(
                            "{}  {}",
                            if state.2.contains(i) { "✓" } else { " " },
                            all[*i]
                        ))
                        .into()
                    })
                    .collect::<Vec<_>>(),
            ))));
        }
    };
    app.on_refresh(update.clone());
    update("".into(), false);
    app.on_toggle(move |row, desc| {
        let search = {
            let mut s = state.borrow_mut();
            if let Some(&i) = s.1.get(row as usize) {
                if !s.2.remove(&i) {
                    s.2.insert(i);
                }
            }
            s.0.clone()
        };
        update(search.into(), desc);
    });
    let weak = app.as_weak();
    let gallery = move |i: i32| {
        if let Some(a) = weak.upgrade() {
            let asset = ["gate", "workshop", "portal"][i as usize];
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join(format!("../../public/art/{asset}.png"));
            if let Ok(photo) = art::load(&path) {
                a.set_photo(photo);
            }
        }
    };
    gallery(0);
    app.on_gallery(gallery);
    app.run()
}
