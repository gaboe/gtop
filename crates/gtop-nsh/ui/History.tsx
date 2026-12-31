import {
  History as Rust,
  HistoryTable,
  HistoryTape,
  Lit,
  ProcessList,
  SearchBar,
  WellDots,
  type ControlsView,
  type HistoryColors,
  type LiveView,
  type MomentView,
  type SpanView,
} from "gtop/native";
import { Text, View, type JSX, type ViewProps } from "nsh";

import { Label, labelStyle, tracked } from "./label";
import { MomentPanel } from "./MomentPanel";

type Read<T> = () => T | null | undefined;

const spans = [
  { hours: null, name: "LIVE", id: "view-live" },
  { hours: 1, name: "1 H", id: "view-1h" },
  { hours: 8, name: "8 H", id: "view-8h" },
  { hours: 24, name: "24 H", id: "view-24h" },
] as const;

const fixed = { flexGrow: 0, flexShrink: 0 } as const;
const column = { flexDirection: "column", flex: 1, minWidth: 0, gap: 8 } as const;

function Lamp(props: { colors: HistoryColors; color: string; lit: boolean }) {
  return (
    <View
      style={{
        ...fixed,
        width: 6,
        height: 6,
        backgroundColor: props.lit ? props.color : props.colors.segOff,
        boxShadow: props.lit && !props.colors.light ? `0 0 6px 1px ${props.color}88` : "none",
      }}
    />
  );
}

/** A button of the nav row: the frame and padding all of them share. */
function NavButton(props: Pick<ViewProps, "testID" | "onPress" | "hoverStyle"> & {
  colors: HistoryColors;
  active?: boolean;
  lamp?: boolean;
  children: JSX.Element;
}) {
  return (
    <View
      testID={props.testID}
      onPress={props.onPress}
      hoverStyle={props.hoverStyle}
      style={{
        flexDirection: "row",
        alignItems: "center",
        gap: props.lamp ? 8 : 0,
        paddingHorizontal: 12,
        paddingVertical: 7,
        borderWidth: 1,
        borderColor: props.active ? props.colors.ruleHi : props.colors.rule,
        backgroundColor: props.active ? props.colors.plate2 : props.colors.plate,
        cursor: "pointer",
      }}
    >
      {props.children}
    </View>
  );
}

function NavRow(props: { view: ControlsView }) {
  return (
    <View style={{ flexDirection: "row", width: "100%", gap: 6 }}>
      <Each of={spans}>
        {(span) => {
          const active = () => (props.view.span ?? null) === span().hours;
          return (
            <NavButton
              testID={span().id}
              colors={props.view.colors}
              active={active()}
              lamp
              onPress={() => Rust.setSpan(span().hours)}
            >
              <Lamp colors={props.view.colors} color={props.view.colors.ok} lit={active()} />
              <Label color={active() ? props.view.colors.silk : props.view.colors.silkDim} text={span().name} />
            </NavButton>
          );
        }}
      </Each>
      <View style={{ flex: 1, minWidth: 0 }}>
        <SearchBar />
      </View>
      <NavButton testID="pause" colors={props.view.colors} lamp onPress={() => Rust.togglePause()}>
        <Lamp colors={props.view.colors} color={props.view.paused ? props.view.colors.hot : props.view.colors.ok} lit />
        <Label color={props.view.colors.silkDim} text={props.view.paused ? "PAUSED" : "RUNNING"} />
      </NavButton>
      <NavButton
        testID="settings"
        colors={props.view.colors}
        hoverStyle={{ backgroundColor: props.view.colors.plate2 }}
        onPress={() => Rust.toggleSettings()}
      >
        <Label color={props.view.colors.silkDim} text="SETTINGS · S" />
      </NavButton>
    </View>
  );
}

function MetricTabs(props: { view: ControlsView }) {
  return (
    <View style={{ flexDirection: "row", flexWrap: "wrap", gap: 2 }}>
      <Each of={props.view.tabs} key={(tab) => tab.id}>
        {(tab) => {
          const active = () => tab().id === props.view.metric;
          return (
            <View
              onPress={() => Rust.setMetric(tab().id)}
              style={{
                flexDirection: "row",
                alignItems: "center",
                justifyContent: "center",
                height: 24,
                paddingHorizontal: 8,
                borderWidth: 1,
                borderColor: props.view.colors.ruleHi,
                backgroundColor: active() ? props.view.colors.led : props.view.colors.readout,
                cursor: "pointer",
              }}
            >
              <Text
                class="whitespace-nowrap"
                style={{ ...labelStyle, fontSize: 9, color: active() ? props.view.colors.onLed : props.view.colors.silk }}
              >
                {tracked((active() ? "■ " : "□ ") + tab().label)}
              </Text>
            </View>
          );
        }}
      </Each>
    </View>
  );
}

/** A readout well: the recessed box behind readings, with its dot mesh. */
function Well(props: { colors: HistoryColors; testID?: string; children: JSX.Element }) {
  return (
    <View
      testID={props.testID}
      style={{
        ...fixed,
        position: "relative",
        overflow: "hidden",
        flexDirection: "column",
        gap: 6,
        paddingHorizontal: 12,
        paddingVertical: 10,
        backgroundColor: props.colors.readout,
        borderWidth: 1,
        borderColor: props.colors.wellRule,
      }}
    >
      <WellDots />
      {props.children}
    </View>
  );
}

/** LIVE below the nav row: the LAST HOUR strip over the process table, the moment panel beside them. */
function LiveBody(props: { controls: ControlsView; live: Read<LiveView>; moment: Read<MomentView> }) {
  const colors = () => props.live()?.colors ?? props.controls.colors;
  return (
    <View style={{ flexDirection: "row", flex: 1, minWidth: 0 }}>
      <View style={{ ...column, minHeight: 0 }}>
        <Well testID="live-strip" colors={colors()}>
          <View style={{ flexDirection: "row", flexWrap: "wrap", alignItems: "center", gap: 14 }}>
            <Label color={colors().silkDim} text="LAST HOUR" />
            <MetricTabs view={props.controls} />
            <View style={{ flex: 1 }} />
            <Label color={colors().silkDim} text="V SWITCHES · 1 OPENS THE FULL HOUR" />
          </View>
          <View style={{ flexDirection: "row", flexWrap: "wrap", gap: 16 }}>
            <Each of={props.live()?.leaders ?? []} key="index">
              {(leader) => (
                <View style={{ flexDirection: "row", alignItems: "center", gap: 8 }}>
                  <Label color={colors().silkDim} text={leader().name} />
                  <Lit text={leader().figure} size={15} unit={leader().unit} />
                </View>
              )}
            </Each>
          </View>
          <Label color={colors().silkDim} text={props.live()?.readout ?? ""} />
          <HistoryTape live />
        </Well>
        <ProcessList />
      </View>
      <If when={props.moment()} else={<View />}>
        {(moment) => (
          <View style={{ ...fixed, marginLeft: 8 }}>
            <MomentPanel view={moment()} />
          </View>
        )}
      </If>
    </View>
  );
}

/** A span below the nav row: the readout panel over the history table, the moment panel beside them. */
function SpanBody(props: { controls: ControlsView; span: Read<SpanView>; moment: Read<MomentView> }) {
  const colors = () => props.span()?.colors ?? props.controls.colors;
  return (
    <View style={{ flexDirection: "row", flex: 1, minWidth: 0, gap: 8 }}>
      <View style={column}>
        <Well colors={colors()}>
          <View style={{ flexDirection: "row", justifyContent: "space-between" }}>
            <Label color={colors().silkDim} text={props.span()?.heading ?? ""} />
            <Label color={colors().silkDim} text={props.span()?.recorded ?? ""} />
          </View>
          <MetricTabs view={props.controls} />
          <Label color={colors().silkDim} text={props.span()?.readout ?? ""} />
          <HistoryTape live={false} />
          <View style={{ flexDirection: "row", justifyContent: "space-between" }}>
            <Each of={props.span()?.axis ?? []} key="index">
              {(time) => <Label color={colors().silkDim} text={time()} />}
            </Each>
          </View>
        </Well>
        <HistoryTable />
      </View>
      <If when={props.moment()} else={<View style={{ ...fixed, width: 380 }} />}>
        {(moment) => <MomentPanel view={moment()} />}
      </If>
    </View>
  );
}

export function History(props: {
  controls: ControlsView;
  live: Read<LiveView>;
  span: Read<SpanView>;
  moment: Read<MomentView>;
}) {
  return (
    <View style={column}>
      <NavRow view={props.controls} />
      <If
        when={props.controls.span == null}
        else={<SpanBody controls={props.controls} span={props.span} moment={props.moment} />}
      >
        <LiveBody controls={props.controls} live={props.live} moment={props.moment} />
      </If>
    </View>
  );
}
