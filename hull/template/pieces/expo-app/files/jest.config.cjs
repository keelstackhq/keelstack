// jest-expo, not vitest: React Native needs Metro-style Babel transforms and native module mocks.
module.exports = {
  preset: "jest-expo",
  testPathIgnorePatterns: ["/node_modules/", "/\\.expo/"],
};
