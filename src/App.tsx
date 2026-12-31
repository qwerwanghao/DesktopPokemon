import { Dashboard } from "./windows/dashboard/Dashboard";
import { Session, useSession } from "./windows/dashboard/session";
import "./windows/dashboard/dashboard.css";

export default function App() {
  const session = useSession();
  return (
    <Session.Provider value={session}>
      <Dashboard />
    </Session.Provider>
  );
}
