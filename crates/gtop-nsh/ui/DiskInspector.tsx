// The inspector at the right: the selection, what is worth a look, the folders and
// files, the scan volume, the Trash question and the status line.
import {
  DiskEntries,
  DiskFindings,
  DiskFolderRows,
  DiskQuestion,
  DiskScrews,
  InspectorEdge,
  Disk as Rust,
  Lit,
  type InspectorView,
  type SelectedNode,
} from "gtop/native";
import { Text, View } from "nsh";

import { DiskButton, type DiskTheme } from "./diskButton";
import { Label } from "./label";

const column = { flexDirection: "column" } as const;
const fixed = { flexGrow: 0, flexShrink: 0 } as const;
const body = { flexDirection: "column", flex: 1, minHeight: 0 } as const;

function Node(props: { theme: DiskTheme; node: SelectedNode; details: string[] }) {
  return (
    <>
      <Text testID="disk-selection-name" class="truncate" style={{ minWidth: 0, fontFamily: "Archivo Display", fontSize: 24 }}>
        {props.node.name}
      </Text>
      <Text testID="disk-current-path" class="whitespace-nowrap truncate" style={{ fontSize: 10 }}>
        {props.node.path}
      </Text>
      <Lit text={props.node.figure} size={42} />
      <Text style={{ fontSize: 11 }}>{props.node.bytes}</Text>
      <Each of={props.details} key="index">
        {(line) => <Text style={{ minWidth: 0, fontSize: 10 }}>{line()}</Text>}
      </Each>
      <DiskButton
        theme={props.theme}
        testID="map-trash"
        face="Review cleanup · X"
        value={props.node.path}
        act={(path) => Rust.requestTrash(path)}
      />
    </>
  );
}

function Selection(props: { theme: DiskTheme; view: InspectorView }) {
  return (
    <View style={column}>
      <View testID="disk-selection" style={{ ...column, ...fixed, minWidth: 0, overflow: "hidden", paddingVertical: 8 }}>
        <Label color={props.theme.silkDim} text="SELECTION" />
        <If
          when={props.view.node}
          else={
            <If when={props.view.others != null} else={<Text>Click a tile or choose a folder below.</Text>}>
              <Text>{"Other · " + props.view.others + " items"}</Text>
              <Text>Grouped items cannot be moved to Trash as one item.</Text>
            </If>
          }
        >
          {(node) => <Node theme={props.theme} node={node()} details={props.view.details} />}
        </If>
      </View>
    </View>
  );
}

function Volume(props: { theme: DiskTheme; view: InspectorView }) {
  return (
    <View
      testID="disk-volume"
      style={{ ...column, ...fixed, minWidth: 0, overflow: "hidden", borderTopWidth: 1, borderColor: props.theme.rule, paddingVertical: 8 }}
    >
      <Label color={props.theme.silkDim} text="SCAN VOLUME" />
      <View style={column}>
        <View style={column}>
          <Text class="truncate" style={{ fontSize: 10 }}>{props.view.volume.identity}</Text>
          <Lit text={props.view.volume.free} size={22} />
          <Text style={{ fontSize: 10 }}>{props.view.volume.space}</Text>
        </View>
      </View>
    </View>
  );
}

export function DiskInspector(props: { theme: DiskTheme; view: InspectorView }) {
  return (
    <View testID="disk-inspector" style={{ ...column, ...fixed, position: "relative", width: props.view.width }}>
      <View
        style={{ ...body, position: "relative", backgroundColor: props.theme.plate, borderWidth: 1, borderColor: props.theme.ruleHi }}
      >
        <DiskScrews />
        <View testID="disk-body" style={body}>
          <If when={props.view.hierarchy} else={<DiskFolderRows />}>
            <View style={{ ...body, paddingHorizontal: 12, gap: 6 }}>
              <Selection theme={props.theme} view={props.view} />
              <Label color={props.theme.silkDim} text="WORTH A LOOK · W" />
              <DiskFindings />
              <Label color={props.theme.silkDim} text="FOLDERS AND FILES" />
              <DiskEntries />
              <Volume theme={props.theme} view={props.view} />
            </View>
          </If>
        </View>
        <DiskQuestion />
        <Text testID="disk-status" style={{ paddingHorizontal: 12, paddingVertical: 10, fontSize: 10 }}>
          {props.view.status}
        </Text>
      </View>
      <InspectorEdge />
    </View>
  );
}
