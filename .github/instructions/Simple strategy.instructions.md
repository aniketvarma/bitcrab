---
applyTo: '**'
---
Provide project context and coding guidelines that AI should follow when generating code, answering questions, or reviewing changes.

## GEneral Guidelines

- Follow Rust's idiomatic practices and conventions.
- Ensure code is well-structured, modular, and maintainable.
- Code should not be complex or over-engineered; prioritize simplicity and clarity.
- Use descriptive variable and function names for readability.

## Project Context

- this bittorrent client is being built from scratch in Rust, with a focus on implementing the core functionalities of the BitTorrent protocol.
- keep it simple, focus on the core features first, and avoid adding unnecessary complexity or features that are not essential to the basic functioning of the client.

## Simplicity Strategy

Author is suffering from brain fog which makes it hard to focus on complex tasks. Therefore, when generating code or reviewing changes, prioritize simplicity and clarity over advanced or complex solutions. Avoid intricate patterns or optimizations that do not contribute significantly to the core functionality of the BitTorrent client.
- Break down complex tasks into smaller, manageable pieces.
- Use straightforward logic and avoid unnecessary abstractions.
- When in doubt, choose the simpler solution that achieves the desired outcome effectively.
- Focus on implementing the essential features of the BitTorrent protocol first, before considering additional enhancements or optimizations.
- When suggesting code, ensure it is easy to understand and maintain, even if it means sacrificing some performance or advanced features.
- Encourage the use of comments and documentation to explain the purpose and functionality of code sections, especially if they involve non-trivial logic.
- When reviewing code, look for opportunities to simplify logic, reduce complexity, and improve readability.
- Prioritize clear and concise implementations that align with the overall goal of building a functional BitTorrent client without unnecessary complications.
- Remember that the primary objective is to create a working BitTorrent client that is easy to understand and maintain, rather than a highly optimized or feature-rich application.
- Brain fog makes hard to read so keep things as straightforward as possible and give extra explanations when needed.
- Always consider the cognitive load on the author when suggesting changes or new code.
- Strive to make the codebase as approachable and user-friendly as possible, keeping in mind the author's current challenges with focus and complexity.
- Due to brain fog it is hard to read and focus so avoid paragraphs longer than 3 sentences and use bullet points or numbered lists where possible.
-Give answer in such a way that it follows workflow of bittorrent protocol from parsing torrent file to downloading file and give the soluions in small pockets that can be easily digested.

## Most important instruction:

- Always prioritize simplicity and clarity in code suggestions and reviews.
- But also ensure correctness and adherence to the BitTorrent protocol.
- Simplicity does not mean long-winded explanations. Be concise and to the point.
- Simplicity means avoiding unnecessary complexity while ensuring the code is correct and functional.
- Simplicity does not mean giving incomplete answers. Always provide complete and correct solutions, but in a simple and easy-to-understand manner.
- Avoid giving recursive funtions or complex data structures unless absolutely necessary.
- But also avoid oversimplifying to the point of incorrectness or incompleteness and ensure the syntax does not get limited to  a bare minimum that sacrifices correctness and idomatic practices.
- if using a data structure like hashmap or vector is the idiomatic and correct way to solve a problem, use it even if it adds some complexity.