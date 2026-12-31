// The inspector at the right: the selection, what is worth a look, the folders and
// files, the scan volume, the Trash question and the status line.
import {
  DiskEntries,
  DiskFindings,
  DiskFolderRows,
  DiskScrews,
  InspectorEdge,
  Disk as Rust,
  Lit,
  type InspectorView,
  type QuestionView,
  type SelectedNode,
  type VolumeView,
} from "gtop/native";
import { Text, View } from "nsh";

import { DiskButton, type DiskTheme } from "./diskButton";
import { Label } from "./label";
import { Answers } from "./Question";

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
        value={props.node.key}
        act={(key) => Rust.requestTrash(key)}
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

function Volume(props: { theme: DiskTheme; view: VolumeView }) {
  return (
    <View
      testID="disk-volume"
      style={{ ...column, ...fixed, minWidth: 0, overflow: "hidden", borderTopWidth: 1, borderColor: props.theme.rule, paddingVertical: 8 }}
    >
      <Label color={props.theme.silkDim} text="SCAN VOLUME" />
      <View style={column}>
        <View style={column}>
          <Text class="truncate" style={{ fontSize: 10 }}>{props.view.identity}</Text>
          <Lit text={props.view.free} size={22} />
          <Text style={{ fontSize: 10 }}>{props.view.space}</Text>
        </View>
      </View>
    </View>
  );
}

/** The move to Trash that waits for its answer. */
function TrashQuestion(props: { theme: DiskTheme; view: QuestionView }) {
  return (
    <View
      testID="disk-confirmation"
      role="alertdialog"
      style={{ ...column, ...fixed, gap: 8, padding: 12, borderWidth: 1, borderColor: props.theme.hot }}
    >
      <Text>{props.view.message}</Text>
      <View style={{ flexDirection: "row", gap: 8 }}>
        <Answers
          yes={{ testID: "disk-confirm", face: "Move to Trash · Y" }}
          no={{ testID: "disk-keep", face: "Keep · N" }}
          colors={{ ...props.theme, onLed: props.view.onLed }}
          shown={props.view.proposal}
          answer={(proposal, yes) => Rust.answerTrash(proposal, yes)}
          onLayout={() => Rust.questionDrawn(props.view.proposal)}
        />
      </View>
    </View>
  );
}

export function DiskInspector(props: { theme: DiskTheme; view: InspectorView; question: QuestionView | null | undefined }) {
  return (
    <View testID="disk-inspector" style={{ ...column, ...fixed, position: "relative", width: props.view.width }}>
      <View
        style={{ ...body, position: "relative", backgroundColor: props.theme.plate, borderWidth: 1, borderColor: props.theme.ruleHi }}
      >
        <DiskScrews />
        <View testID="disk-body" style={body}>
          <If when={props.view.volume != null} else={<DiskFolderRows />}>
            <View style={{ ...body, paddingHorizontal: 12, gap: 6 }}>
              <Selection theme={props.theme} view={props.view} />
              <Label color={props.theme.silkDim} text="WORTH A LOOK · W" />
              <DiskFindings />
              <Label color={props.theme.silkDim} text="FOLDERS AND FILES" />
              <DiskEntries />
              <If when={props.view.volume}>
                {(volume) => <Volume theme={props.theme} view={volume()} />}
              </If>
            </View>
          </If>
        </View>
        <Each of={props.question ? [props.question] : []} key={(question) => question.proposal}>
          {(question) => <TrashQuestion theme={props.theme} view={question()} />}
        </Each>
        <Text testID="disk-status" style={{ paddingHorizontal: 12, paddingVertical: 10, fontSize: 10 }}>
          {props.view.status}
        </Text>
      </View>
      <InspectorEdge />
    </View>
  );
}
