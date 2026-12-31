import { Disk } from "gtop/native";
import { Text, View } from "nsh";

import { labelStyle } from "./label";
import { pressShown } from "./pressShown";

/** The colors the explorer draws with: the frame's, and what only its reads carry. */
export type DiskTheme = {
  silk: string;
  silkDim: string;
  plate: string;
  rule: string;
  ruleHi: string;
  plate2: string;
  hot: string;
};

/**
 * A rack button: square, one point rule, its face in bold 10 point labels. A press
 * acts on what the button showed when it began: by default, the command its test id
 * names.
 */
export function DiskButton<T = string>(props: {
  testID: string;
  value?: T;
  act?: (value: T) => void;
  theme: DiskTheme;
  face: string;
  fill?: string;
  flat?: boolean;
  maxWidth?: number;
}) {
  const press = pressShown(
    () => (props.value ?? props.testID) as T,
    (value) => (props.act ? props.act(value) : Disk.command(value as string)),
  );
  return (
    <View
      testID={props.testID}
      {...press}
      hoverStyle={{ backgroundColor: props.theme.plate2 }}
      style={{
        flexDirection: "row",
        alignItems: "center",
        justifyContent: "center",
        height: 32,
        maxWidth: props.maxWidth,
        paddingHorizontal: 10,
        borderWidth: props.flat ? 0 : 1,
        borderColor: props.theme.ruleHi,
        backgroundColor: props.fill,
        cursor: "pointer",
      }}
    >
      <Text class="whitespace-nowrap" style={{ ...labelStyle, color: props.theme.silk }}>
        {props.face}
      </Text>
    </View>
  );
}
