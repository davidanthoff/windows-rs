use super::*;
use std::cell::Cell;

/// A ListView over a virtual source split into groups, with a list header and footer. The last
/// group is large enough that only a fraction of it can be realized. The list can switch to eager
/// `items` and back.
pub(super) struct GroupedListFixture {
    starred: Vec<u64>,
    due: Vec<u64>,
    rest: Vec<u64>,
    show_starred: bool,
    eager: bool,
    /// Ends each row's name.
    suffix: &'static str,
    selected: Option<usize>,
    revision: u64,
    rendered: Rc<Cell<usize>>,
    state: String,
}

#[derive(Clone, Debug)]
pub(super) enum Message {
    ShowStarred(bool),
    Eager(bool),
    StarTen,
    Rename,
    ClearStarred,
    SelectSecondDue,
    Selected(Option<usize>),
    Report,
}

impl Component for GroupedListFixture {
    type Input = ();
    type Message = Message;

    fn create(_: &(), _: &ComponentContext<Self>) -> Self {
        Self {
            starred: vec![1, 2],
            due: vec![10, 11, 12],
            rest: (100..2100).collect(),
            show_starred: true,
            eager: false,
            suffix: "",
            selected: None,
            revision: 0,
            rendered: Rc::default(),
            state: "Mounted".to_string(),
        }
    }

    fn update(&mut self, message: Message, _: &ComponentContext<Self>) {
        eprintln!("grouped list update: {message:?}");
        match message {
            Message::ShowStarred(show) => {
                self.show_starred = show;
                self.state = format!("Starred shown {show}");
            }
            Message::Eager(eager) => {
                self.eager = eager;
                self.state = format!("Eager {eager}");
            }
            Message::Rename => {
                self.suffix = " renamed";
                self.state = "Renamed".to_string();
            }
            Message::StarTen => {
                if let Some(index) = self.due.iter().position(|row| *row == 10) {
                    self.starred.push(self.due.remove(index));
                }
                self.state = "Starred 10".to_string();
            }
            Message::ClearStarred => {
                let cleared = std::mem::take(&mut self.starred);
                self.due.splice(0..0, cleared);
                self.state = "Cleared".to_string();
            }
            Message::SelectSecondDue => {
                self.selected = Some(self.starred_len() + 1);
                self.state = "Selecting".to_string();
            }
            Message::Selected(index) => {
                self.selected = index;
                self.state = format!("Selected {index:?}");
            }
            Message::Report => {
                self.state = format!("Rendered {}", self.rendered.get());
            }
        }
        self.revision += 1;
    }

    fn view(&self, _: &(), context: &mut ViewContext<Self>) -> View {
        let mut groups = Vec::new();
        if self.show_starred {
            groups.push(("starred", &self.starred));
        }
        groups.push(("due", &self.due));
        groups.push(("rest", &self.rest));
        let rows: Rc<Vec<u64>> = Rc::new(
            groups
                .iter()
                .flat_map(|(_, rows)| rows.iter().copied())
                .collect(),
        );
        let lengths = groups.iter().map(|(_, rows)| rows.len());
        let source = VirtualSource::new(
            self.revision,
            rows.len(),
            {
                let rows = Rc::clone(&rows);
                move |index| Key::from(rows[index])
            },
            {
                let rows = Rc::clone(&rows);
                let rendered = Rc::clone(&self.rendered);
                let suffix = self.suffix;
                // A row is named by its root, which UI Automation does not show on its own.
                move |index| -> View {
                    rendered.set(rendered.get() + 1);
                    StackPanel::new()
                        .automation_name(format!("Row {}{suffix}", rows[index]))
                        .children((TextBlock::new().text(format!("Text {}", rows[index])),))
                        .into()
                }
            },
        )
        .groups(lengths);
        let headers: Vec<_> = groups
            .iter()
            .map(|(key, rows)| {
                let header: View = match *key {
                    "starred" => StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .spacing(8.0)
                        .children((
                            TextBlock::new().text(format!("Starred ({})", rows.len())),
                            Button::new()
                                .automation_id("clear-starred")
                                .content("Clear")
                                .on_click(context.message(Message::ClearStarred)),
                        ))
                        .into(),
                    "due" => TextBlock::new().text("Due").into(),
                    _ => TextBlock::new().text("Next actions").into(),
                };
                keyed(*key, header)
            })
            .collect();
        context.window_title("Reactor UI fixture: grouped-list");
        context.window_visuals(WindowVisuals::new().client_size(900.0, 700.0));
        Grid::new()
            .rows([GridLength::Auto, GridLength::Auto, GridLength::Star(1.0)])
            .margin(20.0)
            .children((
                TextBlock::new().automation_id("state").text(&self.state),
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(8.0)
                    .grid_row(1)
                    .children((
                        Button::new()
                            .automation_id("hide-starred")
                            .content("Hide starred")
                            .on_click(context.message(Message::ShowStarred(false))),
                        Button::new()
                            .automation_id("show-starred")
                            .content("Show starred")
                            .on_click(context.message(Message::ShowStarred(true))),
                        Button::new()
                            .automation_id("eager")
                            .content("Eager")
                            .on_click(context.message(Message::Eager(true))),
                        Button::new()
                            .automation_id("lazy")
                            .content("Lazy")
                            .on_click(context.message(Message::Eager(false))),
                        Button::new()
                            .automation_id("rename")
                            .content("Rename")
                            .on_click(context.message(Message::Rename)),
                        Button::new()
                            .automation_id("star-ten")
                            .content("Star 10")
                            .on_click(context.message(Message::StarTen)),
                        Button::new()
                            .automation_id("select-second-due")
                            .content("Select")
                            .on_click(context.message(Message::SelectSecondDue)),
                        Button::new()
                            .automation_id("report")
                            .content("Report")
                            .on_click(context.message(Message::Report)),
                    )),
                self.list(context, source, headers),
            ))
            .into()
    }
}

impl GroupedListFixture {
    fn list(
        &self,
        context: &mut ViewContext<Self>,
        source: VirtualSource,
        headers: Vec<KeyedView>,
    ) -> ListView {
        let list = ListView::new()
            .automation_id("grouped")
            .grid_row(2)
            .selection_mode(ListViewSelectionMode::Single)
            .selected_index(self.selected)
            .on_selection_changed(context.callback(Message::Selected))
            .header(
                TextBlock::new()
                    .automation_id("list-header")
                    .text("Top of the list"),
            )
            .footer(
                TextBlock::new()
                    .automation_id("list-footer")
                    .text("End of the list"),
            );
        if self.eager {
            list.items(
                self.due
                    .iter()
                    .map(|row| DataItem::new(row.to_string(), format!("Item {row}"))),
            )
        } else {
            list.virtual_source(source).keyed_group_headers(headers)
        }
    }

    fn starred_len(&self) -> usize {
        if self.show_starred {
            self.starred.len()
        } else {
            0
        }
    }
}
