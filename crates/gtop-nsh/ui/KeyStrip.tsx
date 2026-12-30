import type { FrameView } from "gtop/native";
import { Text, View } from "nsh";

/** The strip of key hints under the main area, the operation status on its right. */
export function KeyStrip(props: { view: FrameView }) {
  return (
    <View
      testID="keys"
      style={{
        flexDirection: "row",
        flexShrink: 0,
        alignItems: "center",
        gap: 8,
        padding: 8,
        backgroundColor: props.view.plate,
        borderWidth: 1,
        borderColor: props.view.rule,
      }}
    >
      <Each of={props.view.hints} key={(hint) => hint.key}>
        {(hint) => (
          <View style={{ flexDirection: "row", alignItems: "center", gap: 5 }}>
            <View
              style={{
                borderWidth: 1,
                borderColor: props.view.ruleHi,
                paddingHorizontal: 4,
                paddingVertical: 1,
              }}
            >
              <Text class="whitespace-nowrap" style={{ fontFamily: "Silkscreen", fontSize: 8, color: props.view.silk }}>
                {hint().key}
              </Text>
            </View>
            <Text class="whitespace-nowrap" style={{ fontSize: 10, color: props.view.silkDim }}>
              {hint().description}
            </Text>
          </View>
        )}
      </Each>
      <View style={{ flex: 1 }} />
      <If when={props.view.status}>
        {(status) => (
          <Text testID="operation-status" style={{ fontSize: 10, color: props.view.statusColor }}>
            {status()}
          </Text>
        )}
      </If>
    </View>
  );
}
