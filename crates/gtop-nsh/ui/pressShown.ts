import type { ViewProps } from "nsh";

export function pressShown<T>(shown: () => T, act: (value: T) => void) {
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
