// The key strip over fixed hints, for `App.test.tsx`.
import { mount } from "nsh";
import { KeyStrip } from "./KeyStrip";

mount(() => (
  <KeyStrip
    view={{
      ground: "#101010",
      silk: "#f0f0f0",
      silkDim: "#909090",
      plate: "#181818",
      rule: "#303030",
      ruleHi: "#505050",
      hints: [
        { key: "ESC", description: "close" },
        { key: "F", description: "search" },
      ],
      status: "Process stopped.",
      statusColor: "#40c060",
      confirmingKill: false,
    }}
  />
));
