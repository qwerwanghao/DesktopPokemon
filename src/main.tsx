import { createRoot } from "react-dom/client";
import "./style.css";

const route = new URLSearchParams(location.search);
const root = createRoot(document.getElementById("root")!);

async function mount() {
  switch (route.get("window")) {
    case "spotlight": {
      const { Spotlight } = await import("./windows/spotlight/Spotlight");
      root.render(<Spotlight />);
      break;
    }
    case "chat": {
      const { ChatWindowHost } = await import("./windows/chat/ChatWindowHost");
      root.render(<ChatWindowHost />);
      break;
    }
    case "preview3d": {
      const { Preview } = await import("./windows/preview3d/Preview");
      root.render(<Preview />);
      break;
    }
    case "pet-stage": {
      const { Stage } = await import("./windows/pet-stage/Stage");
      root.render(<Stage />);
      break;
    }
    case "vfx-overlay": {
      const { Overlay } = await import("./windows/vfx-overlay/Overlay");
      root.render(<Overlay mask={route.get("mode") === "rest_mask"} />);
      break;
    }
    default: {
      const { default: App } = await import("./App");
      root.render(<App />);
    }
  }
}

void mount();
