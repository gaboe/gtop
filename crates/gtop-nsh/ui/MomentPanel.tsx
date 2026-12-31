import { History as Rust, Lit, MomentRanking, type HistoryColors, type MomentView } from "gtop/native";
import { Text, View } from "nsh";

import { Label, labelStyle } from "./label";
import { pressShown } from "./pressShown";

const hint = "CLICK A RUNNING PROCESS TO OPEN IT. EXITED PROCESSES KEEP ONLY THEIR HISTORY.";
/** Tracked, with a word joiner after each hair space: a line breaks at its real spaces only. */
const unbreakable = Array.from(hint).join("\u{200a}\u{2060}");

function ActionButton(props: {
  view: MomentView;
  colors: HistoryColors;
  testID: string;
  face: string;
  act: (start: number, step: number) => void;
}) {
  const press = pressShown(
    () => ({ start: props.view.start, step: props.view.step }),
    ({ start, step }) => props.act(start, step),
  );
  return (
    <View
      testID={props.testID}
      {...press}
      style={{
        flexDirection: "row",
        alignItems: "center",
        justifyContent: "center",
        paddingHorizontal: 8,
        paddingVertical: 4,
        borderWidth: 1,
        borderColor: props.colors.rule,
        backgroundColor: props.colors.plate,
        cursor: "pointer",
      }}
    >
      <Label color={props.colors.silkDim} text={props.face} />
    </View>
  );
}

/** The picked minutes: their averages and peaks, their processes and the two buttons. */
export function MomentPanel(props: { view: MomentView; colors: HistoryColors }) {
  const dim = () => props.colors.silkDim;
  return (
    <View
      testID="moment-panel"
      style={{
        width: 380,
        height: "100%",
        flexGrow: 0,
        flexShrink: 0,
        flexDirection: "column",
        backgroundColor: props.colors.plate,
        borderWidth: 1,
        borderColor: props.colors.rule,
      }}
    >
      <View style={{ paddingHorizontal: 14, paddingVertical: 12 }}>
        <Label color={dim()} text={props.view.line} />
        <Lit text={props.view.time} size={26} />
      </View>
      <If when={props.view.empty}>
        <View style={{ padding: 14 }}>
          <Text style={{ color: dim() }}>gtop was not running. Nothing was recorded for this span.</Text>
        </View>
      </If>
      <If when={props.view.readings.length > 0}>
        <View style={{ flexDirection: "row", flexWrap: "wrap", gap: 6, padding: 10 }}>
          <Each of={props.view.readings} key="index">
            {(reading) => (
              <View
                style={{
                  width: 170,
                  padding: 8,
                  borderWidth: reading().peak == null ? 0 : 1,
                  borderColor: props.colors.rule,
                }}
              >
                <Label color={dim()} text={reading().label} />
                <Lit text={reading().value} size={18} />
                <If when={reading().peak != null}>
                  <Label color={dim()} text={"PEAK " + reading().peak} />
                </If>
              </View>
            )}
          </Each>
        </View>
      </If>
      <If when={props.view.ranking}>
        {(title) => (
          <View style={{ flexDirection: "column" }}>
            <View style={{ paddingHorizontal: 12, paddingVertical: 8 }}>
              <Label color={dim()} text={title()} />
            </View>
            <MomentRanking />
            <View style={{ paddingHorizontal: 12, paddingVertical: 8 }}>
              <Text style={{ ...labelStyle, color: dim() }}>{unbreakable}</Text>
            </View>
          </View>
        )}
      </If>
      <View style={{ flex: 1 }} />
      <View style={{ flexDirection: "row", padding: 8, gap: 6 }}>
        <ActionButton view={props.view} colors={props.colors} testID="close-moment" face="Close · Esc" act={(start, step) => Rust.closeMoment(start, step)} />
        <If when={props.view.fullHour}>
          <ActionButton view={props.view} colors={props.colors} testID="moment-full-hour" face="Full hour · 1" act={(start, step) => Rust.fullHour(start, step)} />
        </If>
      </View>
    </View>
  );
}
