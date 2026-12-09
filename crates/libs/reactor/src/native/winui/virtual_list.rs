use super::*;

/// A `ListView` whose rows Reactor renders on demand.
///
/// WinUI realizes item containers only for the rows in and near the viewport. Each time it prepares
/// a container for a row (`ContainerContentChanging`), the container gets a pooled shell and Reactor
/// renders the row into it, as it does for an `ItemsRepeater` row; a container that WinUI recycles
/// returns its shell. A grouped source shows its rows under group headers through a
/// `CollectionViewSource`: each group is a property bag holding the header element and the group's
/// keys, and the list's `GroupStyle` presents the header.
pub(super) struct NativeVirtualList {
    list: native::ListView,
    state: Rc<ListState>,
    keys: Arc<Vec<u64>>,
    groups: Option<Arc<[usize]>>,
    layout: ListLayout,
    _changing: windows_core::EventRevoker,
}

struct ListState {
    collection: ObjectId,
    queue: Rc<NativeEventQueue>,
    shells: Rc<RealizedShells>,
    source_revision: Rc<Cell<u64>>,
    positions: RefCell<HashMap<u64, usize>>,
    /// The shell each prepared container shows, by container identity.
    held: RefCell<HashMap<usize, (native::SelectorItem, RealizedContainer)>>,
}

enum ListLayout {
    Unset,
    Flat(ComObject<NativeVirtualSource>),
    Grouped(GroupedSource),
}

struct GroupedSource {
    groups: IObservableVector<IInspectable>,
    entries: Vec<GroupEntry>,
    _view_source: native::CollectionViewSource,
}

struct GroupEntry {
    /// The identity of the header element, which matches a group to its retained header.
    header: usize,
    map: IObservableMap<HSTRING, IInspectable>,
    source: ComObject<NativeVirtualSource>,
}

const GROUP_HEADER_KEY: &str = "Header";

impl NativeVirtualList {
    pub(super) fn new(
        list: &native::ListView,
        collection: ObjectId,
        queue: Rc<NativeEventQueue>,
        shells: Rc<RealizedShells>,
        source_revision: Rc<Cell<u64>>,
    ) -> Result<Self, WinUiError> {
        let state = Rc::new(ListState {
            collection,
            queue,
            shells,
            source_revision,
            positions: RefCell::default(),
            held: RefCell::default(),
        });
        // Rows show Reactor's shells rather than the template that presents data items.
        list.cast::<native::IItemsControl>()?
            .SetItemTemplate(None::<&native::DataTemplate>)?;
        // A grouped source is a collection view, whose current item WinUI would otherwise select
        // whenever the groups change. Only the app selects rows.
        list.cast::<native::ISelector>()?
            .SetIsSynchronizedWithCurrentItem(Some(false))?;
        let changing = {
            let state = Rc::downgrade(&state);
            list.cast::<native::IListViewBase>()?
                .ContainerContentChanging(local::handler(
                    move |_,
                          args: windows_core::InRef<
                        '_,
                        native::ContainerContentChangingEventArgs,
                    >| {
                        let Some(state) = state.upgrade() else {
                            return;
                        };
                        if let Some(args) = args.as_ref() {
                            // WinUI discards a failed preparation; the row stays empty and the
                            // failure is not recoverable here.
                            _ = state.container_changing(args);
                        }
                    },
                ))?
        };
        Ok(Self {
            list: list.clone(),
            state,
            keys: Arc::default(),
            groups: None,
            layout: ListLayout::Unset,
            _changing: changing,
        })
    }

    /// Takes the keys and group lengths of a new source revision. A flat source is updated at
    /// once; a grouped source waits for `sync_groups`, which needs the batch's group headers.
    pub(super) fn set_source(
        &mut self,
        keys: &Arc<Vec<u64>>,
        groups: Option<&Arc<[usize]>>,
    ) -> Result<(), WinUiError> {
        self.keys = Arc::clone(keys);
        self.groups = groups.cloned();
        *self.state.positions.borrow_mut() = keys
            .iter()
            .enumerate()
            .map(|(index, &key)| (key, index))
            .collect();
        if self.groups.is_some() {
            return Ok(());
        }
        if let ListLayout::Flat(source) = &self.layout {
            source.set_keys(Arc::clone(keys))?;
            return Ok(());
        }
        self.release_all()?;
        let source = ComObject::new(NativeVirtualSource::new(Arc::clone(keys))?);
        let items: IObservableVector<IInspectable> = source.to_interface();
        self.items_control()?.SetItemsSource(&items)?;
        self.layout = ListLayout::Flat(source);
        Ok(())
    }

    /// Splits the keys into groups under `headers`, the elements of the `GroupHeaders` relation.
    /// Groups whose headers are unchanged update their keys in place, so WinUI keeps their
    /// containers; a change to the set of headers rebuilds the groups.
    pub(super) fn sync_groups(&mut self, headers: &[native::UIElement]) -> Result<(), WinUiError> {
        let Some(lengths) = self.groups.clone() else {
            return Ok(());
        };
        let mut slices = Vec::with_capacity(lengths.len());
        let mut start = 0;
        for &length in lengths.iter() {
            let end = (start + length).min(self.keys.len());
            slices.push(Arc::new(self.keys[start..end].to_vec()));
            start = end;
        }
        let identities = headers
            .iter()
            .map(|header| Ok(header.cast::<windows_core::IUnknown>()?.as_raw() as usize))
            .collect::<Result<Vec<_>, WinUiError>>()?;
        if !matches!(self.layout, ListLayout::Grouped(_)) {
            self.release_all()?;
            self.layout = ListLayout::Grouped(self.grouped_source()?);
        }
        let ListLayout::Grouped(grouped) = &mut self.layout else {
            unreachable!();
        };
        let unchanged = grouped.entries.len() == slices.len()
            && grouped.entries.len() == identities.len()
            && grouped
                .entries
                .iter()
                .zip(&identities)
                .all(|(entry, identity)| entry.header == *identity);
        if unchanged {
            // Removals first, across all groups, so a key that moves to another group is never
            // in two groups at once.
            for (entry, slice) in grouped.entries.iter().zip(&slices) {
                let kept: HashSet<u64> = slice.iter().copied().collect();
                let current = entry
                    .source
                    .current_keys()
                    .into_iter()
                    .filter(|key| kept.contains(key))
                    .collect::<Vec<_>>();
                entry.source.set_keys(Arc::new(current))?;
            }
            for (entry, slice) in grouped.entries.iter().zip(&slices) {
                entry.source.set_keys(Arc::clone(slice))?;
            }
            return Ok(());
        }
        // A header container keeps its group's header element until WinUI reuses the container;
        // releasing every header first lets the new groups present the same elements.
        for entry in &grouped.entries {
            entry
                .map
                .Insert(&HSTRING::from(GROUP_HEADER_KEY), None::<&IInspectable>)?;
        }
        grouped.groups.Clear()?;
        grouped.entries.clear();
        for ((header, identity), slice) in headers.iter().zip(&identities).zip(&slices) {
            let source = ComObject::new(NativeVirtualSource::new(Arc::clone(slice))?);
            let items: IObservableVector<IInspectable> = source.to_interface();
            let mut values = BTreeMap::new();
            values.insert(
                HSTRING::from(GROUP_HEADER_KEY),
                Some(IInspectable::from(header.clone())),
            );
            values.insert(HSTRING::from("Items"), Some(items.into()));
            let map = IObservableMap::<HSTRING, IInspectable>::from_marshaled(values)?;
            grouped.groups.Append(&IInspectable::from(map.clone()))?;
            grouped.entries.push(GroupEntry {
                header: *identity,
                map,
                source,
            });
        }
        Ok(())
    }

    /// Names the item that shows the row in `container` after the row's root. UI Automation
    /// reads a list item by its own name, then by its item, which for a lazy row is only a token.
    pub(super) fn name_row(
        &self,
        container: RealizedContainer,
        row: &native::UIElement,
    ) -> Result<(), WinUiError> {
        let property = native::AutomationProperties::NameProperty()?;
        let held = self.state.held.borrow();
        if let Some((item, _)) = held.values().find(|(_, realized)| *realized == container) {
            let name = row
                .cast::<native::DependencyObject>()?
                .GetValue(&property)?;
            item.cast::<native::DependencyObject>()?
                .SetValue(&property, &name)?;
        }
        Ok(())
    }

    pub(super) fn is_grouped(&self) -> bool {
        self.groups.is_some()
    }

    fn grouped_source(&self) -> Result<GroupedSource, WinUiError> {
        let view_source = native::XamlReader::Load(
            "<CollectionViewSource \
             xmlns='http://schemas.microsoft.com/winfx/2006/xaml/presentation' \
             IsSourceGrouped='True' ItemsPath='[Items]'/>",
        )?
        .cast::<native::CollectionViewSource>()?;
        let groups = IObservableVector::<IInspectable>::from_marshaled(Vec::new())?;
        view_source.SetSource(&groups)?;
        let items = self.items_control()?;
        let styles = items.GroupStyle()?;
        if styles.Size()? == 0 {
            let style = native::XamlReader::Load(
                "<GroupStyle xmlns='http://schemas.microsoft.com/winfx/2006/xaml/presentation'>\
                 <GroupStyle.HeaderContainerStyle>\
                 <Style TargetType='ListViewHeaderItem'>\
                 <Setter Property='HorizontalContentAlignment' Value='Stretch'/>\
                 </Style>\
                 </GroupStyle.HeaderContainerStyle>\
                 <GroupStyle.HeaderTemplate>\
                 <DataTemplate><ContentPresenter Content='{Binding [Header]}'/></DataTemplate>\
                 </GroupStyle.HeaderTemplate>\
                 </GroupStyle>",
            )?
            .cast::<native::GroupStyle>()?;
            styles.Append(&style)?;
        }
        items.SetItemsSource(&view_source.View()?)?;
        Ok(GroupedSource {
            groups,
            entries: Vec::new(),
            _view_source: view_source,
        })
    }

    fn items_control(&self) -> Result<native::IItemsControl, WinUiError> {
        Ok(self.list.cast::<native::IItemsControl>()?)
    }

    /// Returns every shell before the list's items source is replaced; WinUI does not report the
    /// containers it discards with the old source.
    fn release_all(&self) -> Result<(), WinUiError> {
        let held = std::mem::take(&mut *self.state.held.borrow_mut());
        for (container, realized) in held.into_values() {
            self.state.release(&container, realized, true)?;
        }
        Ok(())
    }
}

impl Drop for NativeVirtualList {
    /// The list's rows were already recycled by the reconciler that is destroying or replacing
    /// it, so the shells are emptied without reporting them again.
    fn drop(&mut self) {
        let held = std::mem::take(&mut *self.state.held.borrow_mut());
        for (container, realized) in held.into_values() {
            _ = self.state.release(&container, realized, false);
        }
    }
}

impl ListState {
    fn container_changing(
        &self,
        args: &native::ContainerContentChangingEventArgs,
    ) -> windows_core::Result<()> {
        let container = args.ItemContainer()?;
        let identity = container.cast::<windows_core::IUnknown>()?.as_raw() as usize;
        // A container is either recycled or prepared for another row; both end its current row.
        let previous = self.held.borrow_mut().remove(&identity);
        if let Some((previous, realized)) = previous {
            self.release(&previous, realized, true)?;
        }
        if args.InRecycleQueue()? {
            return Ok(());
        }
        let token = args
            .Item()?
            .cast::<windows_reference::IReference<u64>>()?
            .Value()?;
        let index = self
            .positions
            .borrow()
            .get(&token)
            .copied()
            .ok_or_else(|| {
                windows_core::Error::new(native::E_FAIL, "list view prepared an unknown item")
            })?;
        let (realized, element) = self.shells.take()?;
        let content = container.cast::<native::IContentControl>()?;
        // The list's template for eager items reaches the container too; it would present the
        // shell through a text binding and draw an empty row.
        content.SetContentTemplate(None::<&native::DataTemplate>)?;
        content.SetContent(&element)?;
        args.SetHandled(true)?;
        self.held
            .borrow_mut()
            .insert(identity, (container, realized));
        self.queue
            .queue_realization(RealizationRequest::RealizeKey {
                collection: self.collection,
                container: realized,
                index,
                token,
            });
        self.queue.realize_now();
        Ok(())
    }

    fn release(
        &self,
        container: &native::SelectorItem,
        realized: RealizedContainer,
        report: bool,
    ) -> windows_core::Result<()> {
        container
            .cast::<native::IContentControl>()?
            .SetContent(None::<&IInspectable>)?;
        container
            .cast::<native::DependencyObject>()?
            .ClearValue(&native::AutomationProperties::NameProperty()?)?;
        if self.shells.release(realized)? && report {
            self.queue.queue_realization(RealizationRequest::Recycle {
                collection: self.collection,
                container: realized,
                source_revision: self.source_revision.get(),
            });
        }
        Ok(())
    }
}
