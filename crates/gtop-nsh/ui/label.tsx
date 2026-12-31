import { Text } from "nsh";

export const labelStyle = { fontFamily: "Archivo Labels", fontWeight: "bold", fontSize: 10 } as const;

/** The letters of a label with a hair space between them, as the Rust labels have. */
export const tracked = (text: string) => Array.from(text).join("\u{200a}");

export function Label(props: { text: string; color?: string }) {
  return <Text style={{ ...labelStyle, color: props.color }}>{tracked(props.text)}</Text>;
}
