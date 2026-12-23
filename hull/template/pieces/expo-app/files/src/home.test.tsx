import { fireEvent, render, screen } from "@testing-library/react-native";
import Home from "../app/index";

test("counts taps", async () => {
  await render(<Home />);
  await fireEvent.press(screen.getByRole("button"));
  expect(screen.getByText("Tapped 1 times")).toBeTruthy();
});
