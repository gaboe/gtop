// The two questions that destroy something: the kill of a process and the move to
// Trash. Both draw their pair of buttons here. An answer acts on what the question
// showed when the press began.
import { ProcessDetails, type KillView } from "gtop/native";
import { effect, Text, View, type ViewRef } from "nsh";

import { labelStyle } from "./label";
import { pressShown } from "./pressShown";

const red = "#ff3b1f";

export type QuestionColors = {
  silk: string;
  ruleHi: string;
  plate2: string;
  hot: string;
  onLed: string;
};

function AnswerButton<T>(props: {
  testID: string;
  face: string;
  danger?: boolean;
  colors: QuestionColors;
  shown: T;
  press: (shown: T) => void;
  ref?: (view: ViewRef) => void;
  onLayout?: () => void;
}) {
  return (
    <View
      testID={props.testID}
      ref={props.ref}
      onLayout={props.onLayout}
      {...pressShown(() => props.shown, (shown) => props.press(shown))}
      hoverStyle={props.danger ? undefined : { backgroundColor: props.colors.plate2 }}
      style={{
        flexDirection: "row",
        flexGrow: 0,
        flexShrink: 0,
        alignItems: "center",
        justifyContent: "center",
        height: 24,
        paddingHorizontal: 10,
        borderWidth: 1,
        borderColor: props.colors.ruleHi,
        backgroundColor: props.danger ? props.colors.hot : undefined,
        cursor: "pointer",
      }}
    >
      <Text
        class="whitespace-nowrap"
        style={{ ...labelStyle, color: props.danger ? props.colors.onLed : props.colors.silk }}
      >
        {props.face}
      </Text>
    </View>
  );
}

/** The answer that destroys, filled with the danger color, and the one that keeps. */
export function Answers<T>(props: {
  /** What the question is about. */
  shown: T;
  yes: { testID: string; face: string };
  no: { testID: string; face: string };
  colors: QuestionColors;
  answer: (shown: T, yes: boolean) => void;
  ref?: (view: ViewRef) => void;
  /** The buttons have their place. */
  onLayout?: () => void;
  /** The question is on screen. */
  drawn: (shown: T) => void;
}) {
  let frame: number | undefined;
  effect(() => () => cancelAnimationFrame(frame));
  const laidOut = () => {
    props.onLayout?.();
    // The batch with this layout is not on screen yet: it is when the next frame starts.
    const shown = props.shown;
    cancelAnimationFrame(frame);
    // The inner frame is asked for after this layout reached the screen: a
    // frame that was already on its way cannot answer for it.
    frame = requestAnimationFrame(() => {
      frame = requestAnimationFrame(() => props.drawn(shown));
    });
  };
  return (
    <>
      <AnswerButton
        testID={props.yes.testID}
        face={props.yes.face}
        danger
        colors={props.colors}
        shown={props.shown}
        press={(shown) => props.answer(shown, true)}
        ref={props.ref}
        onLayout={laidOut}
      />
      <AnswerButton
        testID={props.no.testID}
        face={props.no.face}
        colors={props.colors}
        shown={props.shown}
        press={(shown) => props.answer(shown, false)}
      />
    </>
  );
}

// The last question that took the keyboard: each does so once.
let focused = 0;

function KillStrip(props: { view: KillView; silk: string; ruleHi: string }) {
  let confirm: ViewRef | undefined;
  const colors = (): QuestionColors => ({
    silk: props.silk,
    ruleHi: props.ruleHi,
    plate2: props.view.plate2,
    hot: props.view.hot,
    onLed: props.view.onLed,
  });
  return (
    <View
      testID="kill-confirmation"
      role="alertdialog"
      style={{
        flexDirection: "row",
        flexGrow: 0,
        flexShrink: 0,
        alignItems: "center",
        gap: 12,
        padding: 8,
        backgroundColor: props.view.surface,
        borderWidth: 1,
        borderColor: red,
      }}
    >
      <View style={{ flex: 1, minWidth: 0 }}>
        <Text style={{ color: props.silk }}>{props.view.message}</Text>
      </View>
      <Answers
        yes={{ testID: "confirm-kill", face: "Kill · Y" }}
        no={{ testID: "cancel-kill", face: "Keep · N" }}
        colors={colors()}
        shown={props.view.number}
        answer={(number, yes) => ProcessDetails.answerKill(number, yes)}
        ref={(view) => (confirm = view)}
        drawn={(number) => ProcessDetails.questionDrawn(number)}
        onLayout={() => {
          if (props.view.takesFocus && props.view.number !== focused) {
            focused = props.view.number;
            confirm?.focus();
          }
        }}
      />
    </View>
  );
}

/** The question a kill waits on. Each new question is new buttons. */
export function KillQuestion(props: { view: KillView; silk: string; ruleHi: string }) {
  return (
    <Each of={[props.view]} key={(view) => view.number}>
      {(view) => <KillStrip view={view()} silk={props.silk} ruleHi={props.ruleHi} />}
    </Each>
  );
}
