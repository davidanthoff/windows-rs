use super::*;

const GROUP: i32 = 50026;
const TEXT: i32 = 50020;
const SCROLL_PATTERN: i32 = 10004;
const SELECTION_ITEM_PATTERN: i32 = 10010;

/// A ListView over a grouped virtual source renders only the rows near the viewport, shows each
/// group under its header, and keeps rows and headers in step as groups appear, disappear and
/// trade rows. A button in a group header works, and indexes count rows across all groups.
#[test]
fn grouped_list_virtualizes_and_regroups() -> Result<()> {
    process::run("grouped-list", |ui| {
        ui.name("list-header", "Top of the list")?;
        groups(
            ui,
            &[
                ("Starred (2)", &["Row 1", "Row 2"]),
                ("Due", &["Row 10", "Row 11", "Row 12"]),
            ],
        )?;
        // A row draws its own content, not the item that stands for it.
        shows_text(ui, "Row 1", "Text 1")?;
        ui.invoke("report")?;
        let mounted = rendered(ui, 0)?;
        assert!(mounted < 400, "{mounted} of 2005 rows rendered");

        // Switching to eager items and back replaces the control.
        ui.invoke("eager")?;
        let list = ui.element("grouped")?;
        ui.wait(
            "\"grouped\" shows eager item \"Item 11\"",
            || unsafe {
                let all = ui.client.CreateTrueCondition()?;
                let parts = list.FindAll(TreeScope_Descendants, &all)?;
                for index in 0..parts.Length()? {
                    let part = parts.GetElement(index)?;
                    if part.CurrentControlType()? == TEXT && part.CurrentName()? == "Item 11" {
                        return Ok(true);
                    }
                }
                Ok(false)
            },
            |found| *found,
        )?;
        ui.invoke("lazy")?;
        groups(
            ui,
            &[
                ("Starred (2)", &["Row 1", "Row 2"]),
                ("Due", &["Row 10", "Row 11", "Row 12"]),
            ],
        )?;

        ui.invoke("hide-starred")?;
        groups(
            ui,
            &[
                ("Due", &["Row 10", "Row 11", "Row 12"]),
                ("Next actions", &["Row 100", "Row 101"]),
            ],
        )?;
        ui.invoke("show-starred")?;
        ui.invoke("star-ten")?;
        groups(
            ui,
            &[
                ("Starred (3)", &["Row 1", "Row 2", "Row 10"]),
                ("Due", &["Row 11", "Row 12"]),
            ],
        )?;
        // The Clear button lives in the Starred group's header.
        ui.invoke("clear-starred")?;
        groups(
            ui,
            &[
                ("Starred (0)", &[]),
                ("Due", &["Row 1", "Row 2", "Row 10", "Row 11", "Row 12"]),
            ],
        )?;

        // A realized row's item follows the row's name.
        ui.invoke("rename")?;
        row(ui, "Row 12 renamed")?;

        ui.invoke("select-second-due")?;
        let second = row(ui, "Row 2 renamed")?;
        ui.selected_list_item("grouped", Some(&second))?;
        // A selection made in the list reports its index across all groups.
        let eleventh = row(ui, "Row 11 renamed")?;
        unsafe {
            eleventh
                .GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(SELECTION_ITEM_PATTERN)?
                .Select()
                .ok()?;
        }
        ui.name("state", "Selected Some(3)")?;

        // Scrolling to the end recycles rows and reaches the list footer. Each update renders the
        // realized rows again, so only the rows rendered by the scroll are counted.
        ui.invoke("report")?;
        let before = rendered(ui, mounted)?;
        // The extent of a virtualized list is an estimate until its last rows are realized, so
        // the first scroll to the end can stop short of it.
        let scroll = ui.element("grouped")?;
        ui.wait(
            "scrolling \"grouped\" reaches the list footer",
            || unsafe {
                scroll
                    .GetCurrentPatternAs::<IUIAutomationScrollPattern>(SCROLL_PATTERN)?
                    .SetScrollPercent(-1.0, 100.0)
                    .ok()?;
                std::thread::sleep(Duration::from_millis(100));
                let all = ui.client.CreateTrueCondition()?;
                let elements = scroll.FindAll(TreeScope_Children, &all)?;
                for index in 0..elements.Length()? {
                    let element = elements.GetElement(index)?;
                    if element.CurrentAutomationId()? == "list-footer" {
                        return Ok(!element.CurrentIsOffscreen()?.as_bool());
                    }
                }
                Ok(false)
            },
            |visible| *visible,
        )?;
        ui.name("list-footer", "End of the list")?;
        row(ui, "Row 2099 renamed")?;
        ui.invoke("report")?;
        let scrolled = rendered(ui, before)? - before;
        assert!(
            scrolled < 400,
            "{scrolled} rows rendered while scrolling to the end"
        );
        Ok(())
    })
}

/// Waits until the list's first groups have the given headers and rows.
fn groups(ui: &Automation, expected: &[(&str, &[&str])]) -> Result<()> {
    let list = ui.element("grouped")?;
    let expected: Vec<(String, Vec<String>)> = expected
        .iter()
        .map(|(header, rows)| {
            (
                header.to_string(),
                rows.iter().map(|row| row.to_string()).collect(),
            )
        })
        .collect();
    ui.wait(
        &format!("\"grouped\" groups become {expected:?}"),
        || unsafe {
            let all = ui.client.CreateTrueCondition()?;
            let children = list.FindAll(TreeScope_Children, &all)?;
            let mut groups = Vec::new();
            for index in 0..children.Length()? {
                let group = children.GetElement(index)?;
                if group.CurrentControlType()? != GROUP {
                    continue;
                }
                let mut header = String::new();
                let mut rows = Vec::new();
                let entries = group.FindAll(TreeScope_Children, &all)?;
                for index in 0..entries.Length()? {
                    let entry = entries.GetElement(index)?;
                    let name = String::from_utf16_lossy(&entry.CurrentName()?);
                    match entry.CurrentControlType()? {
                        LIST_ITEM => rows.push(name),
                        TEXT if header.is_empty() => header = name,
                        _ if header.is_empty() => {
                            // A header with controls: its first named text is the title.
                            let parts = entry.FindAll(TreeScope_Descendants, &all)?;
                            for index in 0..parts.Length()? {
                                let part = parts.GetElement(index)?;
                                if part.CurrentControlType()? == TEXT {
                                    header = String::from_utf16_lossy(&part.CurrentName()?);
                                    break;
                                }
                            }
                        }
                        _ => {}
                    }
                }
                groups.push((header, rows));
            }
            Ok(groups)
        },
        |groups: &Vec<(String, Vec<String>)>| {
            groups.len() >= expected.len()
                && groups.iter().zip(&expected).all(
                    |((header, rows), (expected_header, expected_rows))| {
                        header == expected_header
                            && rows.len() >= expected_rows.len()
                            && rows[..expected_rows.len()] == expected_rows[..]
                    },
                )
        },
    )?;
    Ok(())
}

/// Finds the realized row with this name. A row's name comes from the text it shows.
fn row(ui: &Automation, name: &str) -> Result<IUIAutomationElement> {
    let list = ui.element("grouped")?;
    let found = ui.wait(
        &format!("find row {name:?} in \"grouped\""),
        || unsafe {
            let all = ui.client.CreateTrueCondition()?;
            let items = list.FindAll(TreeScope_Descendants, &all)?;
            for index in 0..items.Length()? {
                let item = items.GetElement(index)?;
                if item.CurrentControlType()? == LIST_ITEM
                    && !item.CurrentIsOffscreen()?.as_bool()
                    && item.CurrentName()? == name
                {
                    return Ok(Some(item));
                }
            }
            Ok(None)
        },
        Option::is_some,
    )?;
    Ok(found.unwrap())
}

/// Waits until the row named `name` shows a text that reads `text` with a nonzero size.
fn shows_text(ui: &Automation, name: &str, text: &str) -> Result<()> {
    let item = row(ui, name)?;
    ui.wait(
        &format!("row {name:?} shows {text:?}"),
        || unsafe {
            let all = ui.client.CreateTrueCondition()?;
            let parts = item.FindAll(TreeScope_Descendants, &all)?;
            for index in 0..parts.Length()? {
                let part = parts.GetElement(index)?;
                if part.CurrentControlType()? == TEXT && part.CurrentName()? == text {
                    let bounds = part.CurrentBoundingRectangle()?;
                    return Ok(bounds.right > bounds.left && bounds.bottom > bounds.top);
                }
            }
            Ok(false)
        },
        |shown| *shown,
    )?;
    Ok(())
}

/// Waits for the fixture to report a rendered row count above `previous`.
fn rendered(ui: &Automation, previous: usize) -> Result<usize> {
    let state = ui.wait(
        "fixture reports rendered rows",
        || unsafe {
            let name = ui.element("state").map_err(|error| {
                windows_core::Error::new(windows_core::HRESULT(-1), error.to_string())
            })?;
            Ok(String::from_utf16_lossy(&name.CurrentName()?))
        },
        |state: &String| {
            state
                .strip_prefix("Rendered ")
                .and_then(|count| count.parse::<usize>().ok())
                .is_some_and(|count| count > previous)
        },
    )?;
    Ok(state["Rendered ".len()..].parse()?)
}
