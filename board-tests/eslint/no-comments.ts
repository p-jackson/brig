import type { Rule } from "eslint";

export const noComments: Rule.RuleModule = {
  meta: {
    type: "problem",
    schema: [],
    messages: {
      comment: "Hand-written TypeScript carries no comments, except @ts-expect-error with its description.",
    },
  },
  create: (context) => ({
    Program: () => {
      for (const comment of context.sourceCode.getAllComments()) {
        if (/^\s*@ts-expect-error\b/.test(comment.value) || !comment.loc) continue;
        context.report({ loc: comment.loc, messageId: "comment" });
      }
    },
  }),
};
