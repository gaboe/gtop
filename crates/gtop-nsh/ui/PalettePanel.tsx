import { PaletteHex, Settings, type PaletteRole, type PaletteRow, type PaletteView } from "gtop/native";
import { Scroll, Text, View, type ViewProps } from "nsh";
import { ColorArea, ColorField, ColorPicker, ColorSlider, Input, Popover } from "nsh/base";

const labelFont = { fontFamily: "Archivo Labels", fontWeight: "bold", fontSize: 10 } as const;
const centeredRow = { flexDirection: "row", alignItems: "center", gap: 8 } as const;

function pressShown<T>(shown: () => T, act: (value: T) => void) {
  let pressed: T | undefined;
  return {
    onPressDown: () => { pressed = shown(); },
    onPress: ({ clickCount }: Parameters<NonNullable<ViewProps["onPress"]>>[0]) => {
      const value = clickCount === 0 ? shown() : pressed;
      pressed = undefined;
      if (value !== undefined) act(value);
    },
  };
}

function Label(props: { view: PaletteView; text: string; testID?: string; tracked?: boolean }) {
  return (
    <Text testID={props.testID} style={{ ...labelFont, color: props.view.silkDim }}>
      {props.tracked ? props.text : Array.from(props.text).join("\u200a")}
    </Text>
  );
}

function RackButton(props: Pick<ViewProps, "onPress" | "onPressDown" | "testID" | "disabled"> & {
  view: PaletteView;
  text: string;
  height: number;
  active?: boolean;
}) {
  return (
    <View
      testID={props.testID}
      role="button"
      disabled={props.disabled}
      onPressDown={props.onPressDown}
      onPress={props.onPress}
      style={{
        ...centeredRow,
        justifyContent: "center",
        height: props.height,
        paddingHorizontal: 10,
        borderWidth: 1,
        borderColor: props.view.ruleHi,
        backgroundColor: props.active ? props.view.led : props.view.plate,
        cursor: "pointer",
        opacity: props.disabled ? 0.5 : 1,
      }}
      hoverStyle={{ backgroundColor: props.view.plate2 }}
    >
      <Text
        class="whitespace-nowrap"
        style={{ ...labelFont, color: props.active ? props.view.onLed : props.view.silk }}
      >
        {props.text}
      </Text>
    </View>
  );
}

function PresetRow(props: { view: PaletteView; row: PaletteRow }) {
  const identity = () => ({
    index: props.row.index,
    name: props.row.name,
    revision: props.view.revision,
  });
  const choose = pressShown(identity, ({ index, name, revision }) => Settings.choose(index, name, revision));
  const remove = pressShown(identity, ({ index, name, revision }) => Settings.delete(index, name, revision));
  return (
    <View style={{ flexDirection: "row", gap: 4 }}>
      <View
        testID={"palette-" + props.row.index}
        role="button"
        {...choose}
        style={{
          ...centeredRow,
          gap: 10,
          flex: 1,
          paddingHorizontal: 8,
          paddingVertical: 6,
          borderWidth: 1,
          borderColor: props.row.active ? props.view.silk : props.view.rule,
          cursor: "pointer",
        }}
      >
        <View style={{ flexDirection: "row", borderWidth: 1, borderColor: props.view.ruleHi }}>
          <Each of={props.row.colors} key="index">
            {(color) => <View style={{ width: 12, height: 12, backgroundColor: color() }} />}
          </Each>
        </View>
        <Label view={props.view} text={props.row.label} tracked />
      </View>
      <If when={props.row.saved}>
        <RackButton
          view={props.view}
          testID={"delete-palette-" + props.row.index}
          text="Del"
          height={32}
          {...remove}
        />
      </If>
    </View>
  );
}

function RoleRow(props: { view: PaletteView; role: PaletteRole }) {
  const pick = ({ formatted }: { formatted: string }) => Settings.pickColor(props.role.id, formatted);
  return (
    <View style={centeredRow}>
      <Popover
        open={props.role.open}
        onOpenChange={({ open }) => Settings.openPicker(props.role.id, open)}
        placement="left"
        popupStyle={{ backgroundColor: props.view.plate2, borderWidth: 1, borderColor: props.view.ruleHi, padding: 10 }}
        trigger={
          <View
            testID={"picker-" + props.role.id}
            accessibilityLabel={props.role.name + " color"}
            style={{
              width: 14, height: 14, flexShrink: 0, borderWidth: 1,
              borderColor: props.view.ruleHi, backgroundColor: props.role.color, cursor: "pointer",
            }}
          />
        }
      >
        <View testID={"picker-" + props.role.id + "-popup"} style={{ gap: 8 }}>
          <ColorPicker value={props.role.color} onChange={pick} onChangeEnd={pick}>
            <ColorArea
              accessibilityLabel={props.role.name + " color area"}
              style={{ width: 220, height: 140 }}
              thumbStyle={{ width: 12, height: 12 }}
            />
            <ColorSlider
              colorSpace="hsb"
              channel="hue"
              accessibilityLabel={props.role.name + " hue"}
              style={{ width: 220, height: 20, justifyContent: "center" }}
              trackStyle={{ height: 10 }}
              thumbStyle={{ width: 12, height: 12 }}
            />
            <ColorField accessibilityLabel={props.role.name + " picker hex"} style={{ width: 220, height: 28 }} />
          </ColorPicker>
        </View>
      </Popover>
      <Text style={{ flex: 1, fontSize: 12, color: props.view.silk }}>{props.role.name}</Text>
      <Text testID={"contrast-" + props.role.id} style={{ fontSize: 10, color: props.view.contrastInk }}>
        {props.role.contrast}
      </Text>
      <PaletteHex roleId={props.role.id} />
    </View>
  );
}

export function PalettePanel(props: { view: PaletteView }) {
  const save = pressShown(
    () => ({ drafting: props.view.drafting, active: props.view.active, revision: props.view.revision }),
    ({ drafting, active, revision }) => Settings.save(drafting, active, revision),
  );
  return (
    <Scroll
      testID="palette-panel"
      style={{
        width: 380, height: "100%", flexShrink: 0, minHeight: 0,
        borderWidth: 1, borderColor: props.view.ruleHi, backgroundColor: props.view.plate,
      }}
    >
      <View style={{ gap: 12, padding: 18 }}>
        <Label view={props.view} text="SETTINGS · S" />
        <Text style={{ fontFamily: labelFont.fontFamily, fontSize: 30, color: props.view.silk }}>PALETTE</Text>
        <Label view={props.view} text="PRESETS AND SAVED MIXES                         T CYCLES" />
        <View style={centeredRow}>
          <Label view={props.view} text="CPU SCALE" />
          <View style={{ flex: 1 }} />
          <RackButton view={props.view} testID="cpu-scale-mac" text="% OF MAC" height={24} active={props.view.macScale} onPress={() => Settings.cpuScale("mac")} />
          <RackButton view={props.view} testID="cpu-scale-core" text="% OF CORE" height={24} active={!props.view.macScale} onPress={() => Settings.cpuScale("core")} />
        </View>
        <View style={centeredRow}>
          <Label view={props.view} text="MEMORY" />
          <View style={{ flex: 1 }} />
          <RackButton view={props.view} testID="memory-footprint" text="FOOTPRINT" height={24} active={props.view.footprint} onPress={() => Settings.memory("footprint")} />
          <RackButton view={props.view} testID="memory-resident" text="RSS" height={24} active={!props.view.footprint} onPress={() => Settings.memory("resident")} />
        </View>
        <View style={{ gap: 4 }}>
          <Each of={props.view.rows} key={(row) => props.view.revision + "/" + row.index}>
            {(row) => <PresetRow view={props.view} row={row()} />}
          </Each>
        </View>
        <View style={{ ...centeredRow, justifyContent: "space-between" }}>
          <Label view={props.view} text="MIX YOUR OWN" />
          <RackButton view={props.view} testID="random" text="Random · R" height={32} onPress={() => Settings.random()} />
        </View>
        <Each of={props.view.roles} key={(role) => role.id}>
          {(role) => <RoleRow view={props.view} role={role()} />}
        </Each>
        <Label view={props.view} testID="palette-status" text={props.view.status} tracked />
        <View style={{ flexDirection: "row", gap: 8 }}>
          <Input
            testID="mix-name"
            accessibilityLabel="Mix name"
            placeholder="Name this mix"
            value={props.view.mixName}
            onChange={({ value }) => Settings.name(value)}
            style={{
              flex: 1, minWidth: 0, height: 32, paddingHorizontal: 6, borderWidth: 1,
              borderColor: props.view.ruleHi, backgroundColor: props.view.well, color: props.view.silk, fontSize: 12,
            }}
          />
          <RackButton
            view={props.view} testID="save-palette" text={props.view.saveLabel}
            height={32} disabled={props.view.saveDisabled} {...save}
          />
          <RackButton
            view={props.view} testID="discard-palette" text="Discard"
            height={32} disabled={!props.view.drafting} onPress={() => Settings.discard()}
          />
        </View>
        <View style={{ ...centeredRow, gap: 4 }}>
          <Label view={props.view} text="REFRESH" />
          <Each of={props.view.intervals} key={(choice) => choice.seconds}>
            {(choice) => (
              <RackButton
                view={props.view} testID={"interval-" + choice().seconds} text={choice().label}
                height={24} active={props.view.interval === choice().seconds}
                onPress={() => Settings.interval(choice().seconds)}
              />
            )}
          </Each>
        </View>
        <RackButton view={props.view} testID="close-settings" text="Close · Esc" height={32} onPress={() => Settings.close()} />
      </View>
    </Scroll>
  );
}
