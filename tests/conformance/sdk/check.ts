// SPDX-License-Identifier: Apache-2.0
// Drive one oMLX server with the official OpenAI and Anthropic clients and print
// what a caller observes as one JSON document.
// Usage: node check.ts BASE_URL API_KEY MODEL
import Anthropic from "@anthropic-ai/sdk";
import OpenAI from "openai";

const [baseUrl, apiKey, model] = process.argv.slice(2);
const openai = new OpenAI({ apiKey, baseURL: `${baseUrl}/v1`, maxRetries: 0 });
const anthropic = new Anthropic({ apiKey, baseURL: baseUrl, maxRetries: 0 });
const messages = [{ role: "user" as const, content: "hello world" }];
// The 1.20 Anthropic types no longer declare temperature; the server reads it.
const greedy: object = { temperature: 0 };

const models: string[] = [];
for await (const entry of openai.models.list()) {
  models.push(entry.id);
}

const chat = await openai.chat.completions.create({
  model,
  messages,
  max_tokens: 8,
  temperature: 0,
});

let chatStreamText = "";
let chatStreamFinish: string | null = null;
let chatStreamUsage: OpenAI.CompletionUsage | null | undefined = null;
const chatStream = await openai.chat.completions.create({
  model,
  messages,
  max_tokens: 8,
  temperature: 0,
  stream: true,
  stream_options: { include_usage: true },
});
for await (const chunk of chatStream) {
  for (const choice of chunk.choices) {
    chatStreamText += choice.delta.content ?? "";
    chatStreamFinish = choice.finish_reason ?? chatStreamFinish;
  }
  chatStreamUsage = chunk.usage ?? chatStreamUsage;
}

const message = await anthropic.messages.create({
  model,
  messages,
  max_tokens: 8,
  ...greedy,
});

let messageStreamText = "";
let messageStreamStop: string | null = null;
const messageStream = await anthropic.messages.create({
  model,
  messages,
  max_tokens: 8,
  ...greedy,
  stream: true,
});
for await (const event of messageStream) {
  if (event.type === "content_block_delta" && event.delta.type === "text_delta") {
    messageStreamText += event.delta.text;
  } else if (event.type === "message_delta") {
    messageStreamStop = event.delta.stop_reason;
  }
}

const text = (blocks: Anthropic.ContentBlock[]) =>
  blocks.map((block) => (block.type === "text" ? block.text : "")).join("");

console.log(
  JSON.stringify({
    models,
    chat: {
      text: chat.choices[0].message.content,
      finish_reason: chat.choices[0].finish_reason,
      usage: [chat.usage?.prompt_tokens, chat.usage?.completion_tokens],
    },
    chat_stream: {
      text: chatStreamText,
      finish_reason: chatStreamFinish,
      usage: [chatStreamUsage?.prompt_tokens, chatStreamUsage?.completion_tokens],
    },
    messages: {
      text: text(message.content),
      stop_reason: message.stop_reason,
      usage: [message.usage.input_tokens, message.usage.output_tokens],
    },
    messages_stream: { text: messageStreamText, stop_reason: messageStreamStop },
  }),
);
