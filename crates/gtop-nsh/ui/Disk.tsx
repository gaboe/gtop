// The disk explorer: the title row, the scan shelf, the map column and its menus.
import {
  Disk as Rust,
  DiskFilter,
  DiskHover,
  DiskMap,
  DiskSiblings,
  type DisclosureView,
  type FrameView,
  type InspectorView,
  type KindLegend,
  type MapView,
  type NavigationView,
  type QuestionView,
  type ShelfView,
} from "gtop/native";
import { Text, View } from "nsh";

import { DiskButton, type DiskTheme } from "./diskButton";
import { DiskInspector } from "./DiskInspector";
import { Label } from "./label";

type Read<T> = () => T | null | undefined;

export type DiskReads = {
  frame: Read<FrameView>;
  shelf: Read<ShelfView>;
  navigation: Read<NavigationView>;
  map: Read<MapView>;
  legend: Read<KindLegend[]>;
  disclosure: Read<DisclosureView>;
  inspector: Read<InspectorView>;
  question: Read<QuestionView>;
};

const help = [
  "Arrows / HJKL   Select a tile",
  "W               Findings",
  "↑ ↓ / Enter     Choose / inspect finding",
  "Enter           Open folder",
  "Backspace       Up one folder",
  "Tab             Files list",
  "B / F           Back / Forward",
  "M               Next mode",
  "/               Filter",
  "[ / ]           Fewer / more levels",
  "+ / − / 0       Zoom / reset",
  "X               Review cleanup",
  "C / R           Cancel / scan again",
  "S / V           Scan / View menu",
  "D               Back to Top",
  "Esc             Back out, then Top",
];

const modes = [
  { id: "map-mode-0", face: "Space" },
  { id: "map-mode-1", face: "File count" },
  { id: "map-mode-2", face: "Age" },
] as const;

const row = { flexDirection: "row", alignItems: "center", gap: 8 } as const;
const column = { flexDirection: "column", gap: 8 } as const;
const fixed = { flexGrow: 0, flexShrink: 0 } as const;
const spacer = { flex: 1 } as const;

function Shelf(props: { theme: DiskTheme; view: ShelfView }) {
  return (
    <View
      testID="controls-scan-shelf"
      style={{ ...row, gap: 12, padding: 8, backgroundColor: props.theme.plate, borderWidth: 1, borderColor: props.theme.ruleHi }}
    >
      <View style={{ ...row, flex: 1, minWidth: 0 }}>
        <Label color={props.theme.silkDim} text="SCAN" />
        <Text testID="disk-root" class="truncate" style={{ flex: 1, minWidth: 0, fontSize: 12 }}>
          {props.view.root}
        </Text>
        <DiskButton theme={props.theme} testID="controls-source" face="Change… · S" />
        <If when={props.view.previous}>
          <Text testID="controls-previous-result" style={{ fontSize: 10, color: props.theme.hot }}>Previous result</Text>
        </If>
      </View>
      <View style={{ ...row, ...fixed }}>
        <Text testID="controls-scan-status" class="whitespace-nowrap" style={{ fontSize: 10, color: props.theme.silkDim }}>
          {props.view.status}
        </Text>
        <If when={props.view.scanning}>
          <DiskButton theme={props.theme} testID="disk-cancel" face="Cancel · C" />
        </If>
        <DiskButton theme={props.theme} testID="disk-rescan" face="Scan again · R" />
      </View>
    </View>
  );
}

function CrumbButtons(props: { theme: DiskTheme; index: number; label: string; folder: string; menu: boolean }) {
  const shown = () => ({ index: props.index, folder: props.folder });
  return (
    <>
      <DiskButton
        theme={props.theme}
        testID={"map-crumb-" + props.index}
        face={props.label}
        maxWidth={180}
        value={shown()}
        act={({ index, folder }) => Rust.enterCrumb(index, folder)}
      />
      <If when={props.menu}>
        <DiskButton
          theme={props.theme}
          testID={"map-siblings-" + props.index}
          face="▾"
          value={shown()}
          act={({ index, folder }) => Rust.toggleSiblings(index, folder)}
        />
      </If>
    </>
  );
}

function Navigation(props: { theme: DiskTheme; view: NavigationView }) {
  return (
    <View
      testID="controls-navigation"
      style={{ ...column, gap: 4, padding: 6, backgroundColor: props.theme.plate, borderWidth: 1, borderColor: props.theme.rule }}
    >
      <View style={{ ...column, gap: 4 }}>
        <View style={{ ...row, flexWrap: "wrap", gap: 4 }}>
          <DiskButton theme={props.theme} testID="map-back" face="Back" />
          <DiskButton theme={props.theme} testID="map-forward" face="Forward" />
          <DiskButton theme={props.theme} testID="controls-up" face="Up" />
          <Each of={props.view.crumbs} key="index">
            {(crumb, index) => (
              <CrumbButtons theme={props.theme} index={index()} label={crumb().label} folder={crumb().key} menu={crumb().menu} />
            )}
          </Each>
        </View>
        <If when={props.view.siblings}>
          <DiskSiblings />
        </If>
      </View>
    </View>
  );
}

function Toolbar(props: { theme: DiskTheme; view: MapView }) {
  return (
    <View style={column}>
      <View style={row}>
        <Label color={props.theme.silkDim} text="MAP BY" />
        <View style={{ flexDirection: "column" }}>
          <View style={{ flexDirection: "row", borderWidth: 1, borderColor: props.theme.ruleHi }}>
            <Each of={modes}>
              {(mode) => {
                const chosen = () => props.view.mode === mode().id;
                return (
                  <DiskButton
                    theme={props.theme}
                    testID={mode().id}
                    face={mode().face}
                    flat
                    fill={chosen() ? props.view.selection : props.theme.plate}
                    act={(id) => Rust.setMode(id)}
                  />
                );
              }}
            </Each>
          </View>
        </View>
        <View style={spacer} />
        <DiskFilter />
        <DiskButton theme={props.theme} testID="controls-view" face="View · V" />
      </View>
      <View style={{ flexDirection: "column" }}>
        <View style={{ flexDirection: "column" }}>
          <Text testID="map-hint" style={{ fontSize: 10, color: props.theme.silkDim }}>{props.view.hint}</Text>
        </View>
      </View>
    </View>
  );
}

function Legend(props: { theme: DiskTheme; view: MapView; kinds: KindLegend[] }) {
  const small = () => ({ fontSize: 10, color: props.theme.silkDim });
  return (
    <View style={{ flexDirection: "column" }}>
      <View testID="map-kind-legend" style={{ flexDirection: "row", flexWrap: "wrap", gap: 6 }}>
        <Each of={props.kinds} key="index">
          {(kind) => (
            <View style={{ ...row, gap: 3 }}>
              <View style={{ width: 8, height: 8, backgroundColor: kind().color }} />
              <Text style={small()}>{kind().label}</Text>
            </View>
          )}
        </Each>
        <Text style={small()}>//// Rebuildable or reclaimable · inspect before cleanup</Text>
      </View>
      <Text testID="map-matched" style={small()}>{props.view.matched}</Text>
      <DiskHover />
    </View>
  );
}

function Disclosure(props: { theme: DiskTheme; view: DisclosureView; selection: string; top: number; right: number }) {
  const small = () => ({ fontSize: 10, color: props.theme.silkDim });
  return (
    <View
      testID="controls-disclosure"
      style={{
        ...column,
        gap: 6,
        position: "absolute",
        top: props.top,
        right: props.right,
        width: 300,
        padding: 12,
        backgroundColor: props.theme.plate,
        borderWidth: 1,
        borderColor: props.theme.ruleHi,
      }}
    >
      <Label color={props.theme.silkDim} text={props.view.title} />
      <Each of={props.view.rows} key={(item) => item.id}>
        {(item) => (
          <DiskButton
            theme={props.theme}
            testID={item().id}
            face={item().label}
            fill={item().chosen ? props.selection : props.theme.plate}
          />
        )}
      </Each>
      <If when={props.view.menu === "help"}>
        <Each of={help}>
          {(line) => <Text class="whitespace-nowrap" style={small()}>{line()}</Text>}
        </Each>
      </If>
      <Text style={small()}>{props.view.footer}</Text>
    </View>
  );
}

function Workspace(props: { theme: DiskTheme; shelf: ShelfView; navigation: NavigationView; map: MapView; reads: DiskReads }) {
  const source = () => {
    const view = props.reads.disclosure();
    return view?.menu === "source" ? view : null;
  };
  const menu = () => {
    const view = props.reads.disclosure();
    return view && view.menu !== "source" ? view : null;
  };
  return (
    <View style={{ ...column, position: "relative", flex: 1, minHeight: 0 }}>
      <View style={row}>
        <Label color={props.theme.silkDim} text="DISK TREEMAP" />
        <View style={spacer} />
        <DiskButton theme={props.theme} testID="controls-top" face="Back to Top · D" />
      </View>
      <Shelf theme={props.theme} view={props.shelf} />
      <View style={{ flexDirection: "row", flex: 1, minHeight: 0, gap: 8 }}>
        <View style={{ ...column, position: "relative", flex: 1, minWidth: 0, minHeight: 0 }}>
          <Navigation theme={props.theme} view={props.navigation} />
          <Toolbar theme={props.theme} view={props.map} />
          <DiskMap />
          <Legend theme={props.theme} view={props.map} kinds={props.reads.legend() ?? []} />
          <View style={row}>
            <View style={spacer} />
            <DiskButton theme={props.theme} testID="controls-help" face="Keys · ?" />
          </View>
          <If when={menu()}>
            {(view) => <Disclosure theme={props.theme} view={view()} selection={props.map.selection} top={70} right={0} />}
          </If>
        </View>
        <If when={props.reads.inspector()}>
          {(view) => <DiskInspector theme={props.theme} view={view()} question={props.reads.question()} />}
        </If>
      </View>
      <If when={source()}>
        {(view) => <Disclosure theme={props.theme} view={view()} selection={props.map.selection} top={84} right={8} />}
      </If>
    </View>
  );
}

export function DiskWorkspace(props: { reads: DiskReads }) {
  // Every part comes in the same turn; the screen waits for all of them.
  const parts = () => {
    const frame = props.reads.frame();
    const shelf = props.reads.shelf();
    const navigation = props.reads.navigation();
    const map = props.reads.map();
    if (!frame || !shelf || !navigation || !map) return null;
    const theme: DiskTheme = {
      silk: frame.silk,
      silkDim: frame.silkDim,
      plate: frame.plate,
      rule: frame.rule,
      ruleHi: frame.ruleHi,
      plate2: shelf.plate2,
      hot: shelf.hot,
    };
    return { theme, shelf, navigation, map };
  };
  return (
    <If when={parts()}>
      {(parts) => (
        <Workspace
          theme={parts().theme}
          shelf={parts().shelf}
          navigation={parts().navigation}
          map={parts().map}
          reads={props.reads}
        />
      )}
    </If>
  );
}
