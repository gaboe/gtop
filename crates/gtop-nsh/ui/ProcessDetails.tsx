import {
  DetailsAnalysis,
  DetailsBody,
  DetailsCpu,
  DetailsEnvironment,
  DetailsFrame,
  DetailsReadouts,
  ProcessDetails as Details,
  type DetailsView,
} from "gtop/native";
import { Scroll, Text, View, type ViewProps } from "nsh";
import { pressShown } from "./pressShown";

const label = { fontFamily: "Archivo Labels", fontWeight: "bold", fontSize: 10 } as const;
const value = { width: "100%", minWidth: 0, fontFamily: "JetBrains Mono", fontSize: 12, userSelect: "text" } as const;
const inset = { paddingHorizontal: 12, paddingVertical: 10, flexShrink: 0 } as const;
const row = { flexDirection: "row", alignItems: "center", gap: 8 } as const;
const tracked = (text: string) => Array.from(text).join("\u200a");

function section(view: DetailsView) {
  return { ...inset, borderBottomWidth: 1, borderColor: view.rule };
}

function RackButton(props: Pick<ViewProps, "testID" | "onPress" | "onPressDown"> & {
  view: DetailsView;
  face: string;
  copy?: boolean;
  danger?: boolean;
}) {
  return (
    <View
      testID={props.testID}
      role="button"
      accessibilityLabel={props.face}
      disabled={props.danger && props.view.exited}
      onPressDown={props.onPressDown}
      onPress={props.onPress}
      hoverStyle={props.danger ? undefined : { backgroundColor: props.view.plate2 }}
      style={{
        ...row,
        justifyContent: "center",
        height: props.copy ? 24 : 32,
        paddingHorizontal: props.copy ? 8 : 10,
        flex: props.copy ? undefined : 1,
        borderWidth: 1,
        borderColor: props.view.ruleHi,
        cursor: "pointer",
        backgroundColor: props.danger ? props.view.hot : undefined,
        opacity: props.danger && props.view.exited ? 0.4 : 1,
      }}
    >
      <Text class="whitespace-nowrap" style={{ ...label, color: props.danger ? props.view.onLed : props.view.silk }}>
        {props.face}
      </Text>
    </View>
  );
}

function SectionHeader(props: {
  view: DetailsView;
  part: "executable" | "arguments" | "command";
  title: string;
}) {
  const copy = pressShown(() => props.view.key, (key) => Details.copy(props.part, key));
  return (
    <View style={{ ...row, justifyContent: "space-between", marginTop: props.part === "arguments" ? 4 : 0 }}>
      <Text class="whitespace-nowrap" style={{ ...label, color: props.view.silkDim }}>
        {tracked(props.title)}
      </Text>
      <RackButton view={props.view} face="COPY" copy testID={"copy-" + props.part} {...copy} />
    </View>
  );
}

export function ProcessDetails(props: { view: DetailsView }) {
  const kill = pressShown(() => props.view.key, (key) => Details.requestKill(key));
  return (
    <DetailsFrame>
      <View testID="detail-header" style={{ flexShrink: 0 }}>
        <If when={props.view.exitLine}>
          {(line) => (
            <View testID="detail-exit-marker" style={section(props.view)}>
              <Text style={{ ...label, color: props.view.silkDim }}>{line()}</Text>
            </View>
          )}
        </If>
        <View style={section(props.view)}>
          <Text testID="detail-identity" class="whitespace-nowrap truncate" style={{ ...label, color: props.view.silkDim }}>
            {props.view.identity}
          </Text>
          <Text class="whitespace-nowrap truncate" style={{ ...label, color: props.view.silkDim }}>
            CLICK ANOTHER ROW TO SWITCH
          </Text>
          <Text
            testID="detail-process-title"
            class="whitespace-nowrap truncate"
            style={{ pointerEvents: "none", minWidth: 0, fontFamily: "Archivo Display", fontWeight: 800, fontSize: 30, color: props.view.silk }}
          >
            {props.view.title}
          </Text>
        </View>
      </View>
      <DetailsBody>
        <View style={{ flexShrink: 0 }}>
          <DetailsCpu />
          <DetailsAnalysis />
          <DetailsReadouts />
          <View style={section(props.view)}>
            <SectionHeader view={props.view} part="executable" title="EXECUTABLE" />
            <Text testID="executable-value" style={{ ...value, color: props.view.silkDim }}>
              {props.view.directory}<Text style={{ color: props.view.led }}>{props.view.file}</Text>
            </Text>
            <SectionHeader view={props.view} part="arguments" title={"ARGUMENTS · " + props.view.arguments.length} />
            <Text testID="arguments-value" style={{ ...value, color: props.view.cmd }}>
              <If when={props.view.arguments.length} else="none">
                <Each of={props.view.arguments} key="index">
                  {(argument, index) => (
                    <Text style={{ color: argument().flag ? props.view.led : props.view.cmd }}>
                      {argument().text + (index() + 1 < props.view.arguments.length ? "\n" : "")}
                    </Text>
                  )}
                </Each>
              </If>
            </Text>
          </View>
          <If when={props.view.command != null}>
            <View style={section(props.view)}>
              <SectionHeader view={props.view} part="command" title="COMMAND" />
              <Scroll testID="command-scroll" style={{ maxHeight: 192, minWidth: 0, marginTop: 4, padding: 8, backgroundColor: props.view.well }}>
                <Text testID="command-value" style={{ ...value, color: props.view.cmd }}>{props.view.command ?? ""}</Text>
              </Scroll>
            </View>
          </If>
          <DetailsEnvironment />
        </View>
      </DetailsBody>
      <View style={{ ...inset, ...row }}>
        <RackButton view={props.view} testID="close-details" face="Close · Esc" onPress={() => Details.close()} />
        <RackButton view={props.view} testID="kill" face="Kill · X" danger {...kill} />
      </View>
    </DetailsFrame>
  );
}
