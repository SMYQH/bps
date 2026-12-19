import { createRoot } from "react-dom/client";
import { useState, useEffect } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Button } from "./components/ui/button";
import mark from "./mark.svg";
import "./theme.css";
function App() {
  const [running, set] = useState(false);
  useEffect(() => {
    invoke<boolean>("get_status").then(set);
  }, []);
  return (
    <main>
      <img width={44} src={mark} />
      <h1>Smarter GPT</h1>
      <Button disabled>{running ? "Running" : "Stopped"}</Button>
    </main>
  );
}
createRoot(document.getElementById("root")!).render(<App />);
