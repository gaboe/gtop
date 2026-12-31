// The window of gtop and the three slots of its layout: the tower, the main area and
// the side panels. The model, its tasks and the views in the slots are Rust.
import {
  AppHost,
  Disk,
  DiskPane,
  type DisclosureView,
  type InspectorView,
  type KillView,
  type KindLegend,
  type QuestionView,
  type MapView,
  type NavigationView,
  type ShelfView,
  Frame,
  type FrameView,
  History,
  type ControlsView,
  type LiveView,
  type MomentView,
  type SpanView,
  ProcessDetails as Details,
  type DetailsView,
  Settings,
  type PaletteView,
  TowerPane,
} from "gtop/native";
import { mount, signal, View } from "nsh";
import { Application, Window } from "nsh/desktop";
import { DiskWorkspace } from "./ui/Disk";
import { History as HistoryViews } from "./ui/History";
import { KillQuestion } from "./ui/Question";
import { KeyStrip } from "./ui/KeyStrip";
import { ProcessDetails } from "./ui/ProcessDetails";
import { PalettePanel } from "./ui/PalettePanel";
import { windowOptions } from "./ui/window";

/** A read of a Rust module: what it shows, once the module has answered. */
function answered<T>(call: Promise<() => T | null>) {
  const answer = signal<{ read: () => T | null } | null>(null);
  call.then((read) => answer.set({ read }));
  return () => answer()?.read();
}

function App() {
  // Rust answers one turn after the call, so the window and its owner do not wait for it.
  const answer = signal<{ read: () => FrameView | null } | null>(null);
  Frame.view().then((read) => answer.set({ read }));
  const frame = () => answer()?.read();
  const settings = signal<{ read: () => PaletteView | null } | null>(null);
  Settings.view().then((read) => settings.set({ read }));
  const details = signal<{ read: () => DetailsView | null } | null>(null);
  Details.view().then((read) => details.set({ read }));
  const shownDetails = () => {
    const view = details()?.read();
    return view ? [view] : [];
  };
  const controls = signal<{ read: () => ControlsView | null } | null>(null);
  History.controls().then((read) => controls.set({ read }));
  const live = signal<{ read: () => LiveView | null } | null>(null);
  History.live().then((read) => live.set({ read }));
  const span = signal<{ read: () => SpanView | null } | null>(null);
  History.span().then((read) => span.set({ read }));
  const moment = signal<{ read: () => MomentView | null } | null>(null);
  History.moment().then((read) => moment.set({ read }));
  const disk = {
    frame,
    shelf: answered<ShelfView>(Disk.shelf()),
    navigation: answered<NavigationView>(Disk.navigation()),
    map: answered<MapView>(Disk.map()),
    legend: answered<KindLegend[]>(Disk.legend()),
    disclosure: answered<DisclosureView>(Disk.disclosure()),
    inspector: answered<InspectorView>(Disk.inspector()),
    question: answered<QuestionView>(Disk.question()),
  };
  const kill = answered<KillView>(Details.question());
  // The text styles the Rust views inside inherit. A view's `style` has no key for them.
  const lettering = () => {
    const color = frame()?.silk;
    return `font-['JetBrains_Mono'] text-[12px]${color ? ` text-[${color}]` : ""}`;
  };
  return (
    <Window {...windowOptions} closeOnPress={false} onClosePress={() => Application.quit()}>
      <AppHost>
        <View
          testID="root"
          class={lettering()}
          style={{
            flex: 1,
            flexDirection: "row",
            padding: 10,
            gap: 8,
            backgroundColor: frame()?.ground,
          }}
          onLayout={({ bounds }) => Frame.firstLayout(bounds.size.width, bounds.size.height)}
        >
          <View testID="tower" style={{ width: 300, flexShrink: 0, minHeight: 0 }}>
            <TowerPane />
          </View>
          <View testID="main" style={{ flex: 1, minWidth: 0, minHeight: 0 }}>
            <If when={controls()?.read()}>
              {(view) => (
                <HistoryViews
                  controls={view()}
                  live={() => live()?.read()}
                  span={() => span()?.read()}
                  moment={() => moment()?.read()}
                />
              )}
            </If>
            <If when={kill()} else={<If when={frame()}>{(view) => <KeyStrip view={view()} />}</If>}>
              {(view) => <KillQuestion view={view()} silk={frame()?.silk ?? ""} ruleHi={frame()?.ruleHi ?? ""} />}
            </If>
            <DiskPane>
              <DiskWorkspace reads={disk} />
            </DiskPane>
          </View>
          <View testID="side" style={{ flexDirection: "column", flexShrink: 0, minHeight: 0 }}>
            <Each of={shownDetails()} key={(view) => view.key}>
              {(view) => <ProcessDetails view={view()} />}
            </Each>
            <If when={settings()?.read()}>
              {(view) => <PalettePanel view={view()} />}
            </If>
          </View>
        </View>
      </AppHost>
    </Window>
  );
}

mount(App);
