import { readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import ts from "typescript";
import { describe, expect, it } from "vitest";

const repoRoot = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const playbackCommands = new Set(["play_macro", "pause_macro", "stop_macro"]);

describe("runtime state policy", () => {
  it("does not assign playback state from playback command snapshots", () => {
    const fileName = resolve(repoRoot, "src/App.tsx");
    const sourceText = readFileSync(fileName, "utf8");
    const sourceFile = ts.createSourceFile(fileName, sourceText, ts.ScriptTarget.Latest, true);
    const offenders: string[] = [];

    const visit = (node: ts.Node) => {
      if (isFunctionLikeWithBody(node)) {
        const calls = collectDirectCalls(node.body);
        if (calls.invokesPlaybackCommand && calls.assignsPlaybackState) {
          const { line, character } = sourceFile.getLineAndCharacterOfPosition(node.getStart());
          offenders.push(`${line + 1}:${character + 1}`);
        }
      }

      ts.forEachChild(node, visit);
    };

    visit(sourceFile);

    expect(offenders).toEqual([]);
  });
});

function isFunctionLikeWithBody(node: ts.Node): node is ts.Node & { body: ts.Node } {
  return ts.isFunctionLike(node) && "body" in node && Boolean((node as { body?: ts.Node }).body);
}

function collectDirectCalls(root: ts.Node) {
  const calls = {
    invokesPlaybackCommand: false,
    assignsPlaybackState: false,
  };

  const visit = (node: ts.Node) => {
    if (node !== root && ts.isFunctionLike(node)) return;

    if (ts.isCallExpression(node)) {
      if (isSetPlaybackCall(node)) {
        calls.assignsPlaybackState = true;
      }
      if (isPlaybackCommandInvoke(node)) {
        calls.invokesPlaybackCommand = true;
      }
    }

    ts.forEachChild(node, visit);
  };

  visit(root);
  return calls;
}

function isSetPlaybackCall(node: ts.CallExpression): boolean {
  return ts.isIdentifier(node.expression) && node.expression.text === "setPlayback";
}

function isPlaybackCommandInvoke(node: ts.CallExpression): boolean {
  if (!ts.isIdentifier(node.expression) || node.expression.text !== "invoke") {
    return false;
  }

  const command = node.arguments[0];
  return ts.isStringLiteral(command) && playbackCommands.has(command.text);
}
