import { useState } from "react";
import { Pressable, Text, View } from "react-native";

export default function Home() {
  const [count, setCount] = useState(0);
  return (
    <View style={{ flex: 1, alignItems: "center", justifyContent: "center" }}>
      <Pressable accessibilityRole="button" onPress={() => setCount((c) => c + 1)}>
        <Text>{`Tapped ${count} times`}</Text>
      </Pressable>
    </View>
  );
}
