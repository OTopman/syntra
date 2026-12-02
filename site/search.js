// Syntra Documentation Engine: Instant Fuzzy Search & Theme Toggle
const SEARCH_INDEX = [
  {"name":"checker","kind":"module","module":"checker","parent":null,"url":"checker.html","desc":"Experimental Syntra source for type-checking and scope-analysis components."},
  {"name":"Type","kind":"class","module":"checker","parent":null,"url":"checker.html#class-Type","desc":"Type representation in the Syntra semantic model.\n\nEncapsulates primitive types (`int`, `float`, `bool`, `string`, `void"},
  {"name":"isNumeric","kind":"method","module":"checker","parent":"Type","url":"checker.html#method-Type-isNumeric","desc":"Checks if this type represents a scalar numeric type (`int` or `float`)."},
  {"name":"isBool","kind":"method","module":"checker","parent":"Type","url":"checker.html#method-Type-isBool","desc":"Checks if this type represents a scalar boolean type."},
  {"name":"isString","kind":"method","module":"checker","parent":"Type","url":"checker.html#method-Type-isString","desc":"Checks if this type represents a string."},
  {"name":"isVoid","kind":"method","module":"checker","parent":"Type","url":"checker.html#method-Type-isVoid","desc":"Checks if this type represents the `void` return type."},
  {"name":"isAssignableTo","kind":"method","module":"checker","parent":"Type","url":"checker.html#method-Type-isAssignableTo","desc":"Determines whether this type is assignable to the target type under Syntra typing rules.\n\nAllows imp"},
  {"name":"toString","kind":"method","module":"checker","parent":"Type","url":"checker.html#method-Type-toString","desc":"Formats the type into canonical Syntra type syntax (e.g. `\"int\"`, `\"string[]\"`, `\"Context\"`)."},
  {"name":"Int","kind":"method","module":"checker","parent":"Type","url":"checker.html#method-Type-Int","desc":"Constructs the scalar integer type (`int`)."},
  {"name":"Float","kind":"method","module":"checker","parent":"Type","url":"checker.html#method-Type-Float","desc":"Constructs the scalar floating-point type (`float`)."},
  {"name":"Bool","kind":"method","module":"checker","parent":"Type","url":"checker.html#method-Type-Bool","desc":"Constructs the scalar boolean type (`bool`)."},
  {"name":"String","kind":"method","module":"checker","parent":"Type","url":"checker.html#method-Type-String","desc":"Constructs the UTF-8 string type (`string`)."},
  {"name":"Void","kind":"method","module":"checker","parent":"Type","url":"checker.html#method-Type-Void","desc":"Constructs the unit/void type (`void`)."},
  {"name":"Unknown","kind":"method","module":"checker","parent":"Type","url":"checker.html#method-Type-Unknown","desc":"Constructs an un-inferred placeholder type (`unknown`)."},
  {"name":"Class","kind":"method","module":"checker","parent":"Type","url":"checker.html#method-Type-Class","desc":"Constructs a nominal user-defined class type reference."},
  {"name":"Array","kind":"method","module":"checker","parent":"Type","url":"checker.html#method-Type-Array","desc":"Constructs a 1-dimensional array type of the given element type."},
  {"name":"Diagnostic","kind":"class","module":"checker","parent":null,"url":"checker.html#class-Diagnostic","desc":"Structured semantic diagnostic emitted during type checking.\n\nContains error code (e.g. `\"LANG-020\"`), descriptive error"},
  {"name":"toString","kind":"method","module":"checker","parent":"Diagnostic","url":"checker.html#method-Diagnostic-toString","desc":"Formats the diagnostic into a compiler error message line."},
  {"name":"VarSymbol","kind":"class","module":"checker","parent":null,"url":"checker.html#class-VarSymbol","desc":"Variable symbol in lexical scope.\n\nTracks identifier name, semantic type, mutability (`isConst`), and declaration span."},
  {"name":"FnSymbol","kind":"class","module":"checker","parent":null,"url":"checker.html#class-FnSymbol","desc":"Function symbol record with parameter signatures and return type.\n\nTracks function name, formal parameter names, paramet"},
  {"name":"addParam","kind":"method","module":"checker","parent":"FnSymbol","url":"checker.html#method-FnSymbol-addParam","desc":"Registers a formal parameter on this function."},
  {"name":"paramCount","kind":"method","module":"checker","parent":"FnSymbol","url":"checker.html#method-FnSymbol-paramCount","desc":"Returns the total formal parameter count."},
  {"name":"ClassSymbol","kind":"class","module":"checker","parent":null,"url":"checker.html#class-ClassSymbol","desc":"Class symbol table entry tracking fields and methods.\n\nEncapsulates class name, field names, field types, and member met"},
  {"name":"getFieldOffset","kind":"method","module":"checker","parent":"ClassSymbol","url":"checker.html#method-ClassSymbol-getFieldOffset","desc":"Computes the 8-byte slot byte offset of `name`, or `-1` if absent."},
  {"name":"byteSize","kind":"method","module":"checker","parent":"ClassSymbol","url":"checker.html#method-ClassSymbol-byteSize","desc":"Returns the allocation size in bytes for instances of this class (minimum 8 bytes)."},
  {"name":"addField","kind":"method","module":"checker","parent":"ClassSymbol","url":"checker.html#method-ClassSymbol-addField","desc":"Adds a typed field member to the class."},
  {"name":"addMethod","kind":"method","module":"checker","parent":"ClassSymbol","url":"checker.html#method-ClassSymbol-addMethod","desc":"Adds a member method symbol to the class."},
  {"name":"getFieldType","kind":"method","module":"checker","parent":"ClassSymbol","url":"checker.html#method-ClassSymbol-getFieldType","desc":"Retrieves the type of a declared field by name."},
  {"name":"hasField","kind":"method","module":"checker","parent":"ClassSymbol","url":"checker.html#method-ClassSymbol-hasField","desc":"Checks if a field exists on this class."},
  {"name":"getMethod","kind":"method","module":"checker","parent":"ClassSymbol","url":"checker.html#method-ClassSymbol-getMethod","desc":"Retrieves a member method symbol by name."},
  {"name":"hasMethod","kind":"method","module":"checker","parent":"ClassSymbol","url":"checker.html#method-ClassSymbol-hasMethod","desc":"Checks if a method exists on this class."},
  {"name":"Scope","kind":"class","module":"checker","parent":null,"url":"checker.html#class-Scope","desc":"Nested lexical scope frame for variable resolution and shadowing.\n\nImplements standard innermost-first scope resolution."},
  {"name":"define","kind":"method","module":"checker","parent":"Scope","url":"checker.html#method-Scope-define","desc":"Declares a variable symbol in this scope frame."},
  {"name":"lookup","kind":"method","module":"checker","parent":"Scope","url":"checker.html#method-Scope-lookup","desc":"Looks up a variable by name within this scope frame (innermost-first)."},
  {"name":"contains","kind":"method","module":"checker","parent":"Scope","url":"checker.html#method-Scope-contains","desc":"Checks if a variable name is defined in this scope frame."},
  {"name":"TypeChecker","kind":"class","module":"checker","parent":null,"url":"checker.html#class-TypeChecker","desc":"Experimental Syntra type-checker and semantic-analysis components.\n\nExecutes two-pass semantic analysis:\n- Pass 1 (`coll"},
  {"name":"registerBuiltins","kind":"method","module":"checker","parent":"TypeChecker","url":"checker.html#method-TypeChecker-registerBuiltins","desc":"Registers intrinsic compiler built-in symbols into the symbol table.\n\nRegisters:\n- `print(msg)`\n- `p"},
  {"name":"enterScope","kind":"method","module":"checker","parent":"TypeChecker","url":"checker.html#method-TypeChecker-enterScope","desc":"Pushes a new lexical scope frame onto the scope stack."},
  {"name":"exitScope","kind":"method","module":"checker","parent":"TypeChecker","url":"checker.html#method-TypeChecker-exitScope","desc":"Pops the active lexical scope frame off the scope stack."},
  {"name":"defineVar","kind":"method","module":"checker","parent":"TypeChecker","url":"checker.html#method-TypeChecker-defineVar","desc":"Defines a variable symbol in the topmost lexical scope frame."},
  {"name":"lookupVar","kind":"method","module":"checker","parent":"TypeChecker","url":"checker.html#method-TypeChecker-lookupVar","desc":"Resolves a variable symbol by searching from topmost to outermost scope frame."},
  {"name":"hasVar","kind":"method","module":"checker","parent":"TypeChecker","url":"checker.html#method-TypeChecker-hasVar","desc":"Checks whether a variable is visible in any active lexical scope frame."},
  {"name":"getFunction","kind":"method","module":"checker","parent":"TypeChecker","url":"checker.html#method-TypeChecker-getFunction","desc":"Looks up a registered function symbol by name."},
  {"name":"hasFunction","kind":"method","module":"checker","parent":"TypeChecker","url":"checker.html#method-TypeChecker-hasFunction","desc":"Checks if a global function is declared."},
  {"name":"getClass","kind":"method","module":"checker","parent":"TypeChecker","url":"checker.html#method-TypeChecker-getClass","desc":"Looks up a registered class symbol by name."},
  {"name":"hasClass","kind":"method","module":"checker","parent":"TypeChecker","url":"checker.html#method-TypeChecker-hasClass","desc":"Checks if a class is declared."},
  {"name":"error","kind":"method","module":"checker","parent":"TypeChecker","url":"checker.html#method-TypeChecker-error","desc":"Emits a diagnostic error record with standard error code `\"LANG-020\"`."},
  {"name":"errorCount","kind":"method","module":"checker","parent":"TypeChecker","url":"checker.html#method-TypeChecker-errorCount","desc":"Returns the total number of diagnostic errors recorded."},
  {"name":"hasErrors","kind":"method","module":"checker","parent":"TypeChecker","url":"checker.html#method-TypeChecker-hasErrors","desc":"Checks if any diagnostic errors were encountered during checking."},
  {"name":"parseType","kind":"method","module":"checker","parent":"TypeChecker","url":"checker.html#method-TypeChecker-parseType","desc":"Parses a textual type string into a semantic `Type` instance.\n\nHandles array brackets `[]`, scalar t"},
  {"name":"collectSymbols","kind":"method","module":"checker","parent":"TypeChecker","url":"checker.html#method-TypeChecker-collectSymbols","desc":"Scans the root program AST and populates symbol tables for functions, classes, and namespaces."},
  {"name":"checkProgram","kind":"method","module":"checker","parent":"TypeChecker","url":"checker.html#method-TypeChecker-checkProgram","desc":"Executes complete semantic validation over an AST program tree.\n\nRuns symbol collection followed by "},
  {"name":"checkFunctionDecl","kind":"method","module":"checker","parent":"TypeChecker","url":"checker.html#method-TypeChecker-checkFunctionDecl","desc":"Checks a function declaration, binding its formal parameters into scope and verifying its body."},
  {"name":"checkClassDecl","kind":"method","module":"checker","parent":"TypeChecker","url":"checker.html#method-TypeChecker-checkClassDecl","desc":"Checks a class declaration, verifying fields, constructors, and methods with bound `this` references"},
  {"name":"checkBlock","kind":"method","module":"checker","parent":"TypeChecker","url":"checker.html#method-TypeChecker-checkBlock","desc":"Checks a block statement in an isolated child scope."},
  {"name":"checkStatement","kind":"method","module":"checker","parent":"TypeChecker","url":"checker.html#method-TypeChecker-checkStatement","desc":"Dispatches checking of an individual AST statement."},
  {"name":"validateCallArgsFrom","kind":"method","module":"checker","parent":"TypeChecker","url":"checker.html#method-TypeChecker-validateCallArgsFrom","desc":"Validates argument count and parameter types for a function, method, or constructor call."},
  {"name":"checkVarDecl","kind":"method","module":"checker","parent":"TypeChecker","url":"checker.html#method-TypeChecker-checkVarDecl","desc":"Checks a variable declaration, ensuring initial value is assignable to declared type."},
  {"name":"checkIfStmt","kind":"method","module":"checker","parent":"TypeChecker","url":"checker.html#method-TypeChecker-checkIfStmt","desc":"Checks an `if` conditional statement, asserting condition expression evaluates to `bool`."},
  {"name":"checkWhileStmt","kind":"method","module":"checker","parent":"TypeChecker","url":"checker.html#method-TypeChecker-checkWhileStmt","desc":"Checks a `while` loop statement, asserting loop condition evaluates to `bool`."},
  {"name":"checkReturnStmt","kind":"method","module":"checker","parent":"TypeChecker","url":"checker.html#method-TypeChecker-checkReturnStmt","desc":"Checks a `return` statement, validating returned expression against enclosing function return type."},
  {"name":"checkExpression","kind":"method","module":"checker","parent":"TypeChecker","url":"checker.html#method-TypeChecker-checkExpression","desc":"Performs type inference and validation on an arbitrary AST expression node.\n\nEvaluates literals, ide"},
  {"name":"codegen","kind":"module","module":"codegen","parent":null,"url":"codegen.html","desc":"Emits x86-64 Intel-syntax assembly for the verified SIR subset and fails closed on any unsupported SIR opcode or termina"},
  {"name":"AsmInstruction","kind":"class","module":"codegen","parent":null,"url":"codegen.html#class-AsmInstruction","desc":"Native Assembly Instruction representation."},
  {"name":"toString","kind":"method","module":"codegen","parent":"AsmInstruction","url":"codegen.html#method-AsmInstruction-toString","desc":""},
  {"name":"AsmBlock","kind":"class","module":"codegen","parent":null,"url":"codegen.html#class-AsmBlock","desc":"Native Assembly Basic Block with label and sequential instruction stream."},
  {"name":"emit","kind":"method","module":"codegen","parent":"AsmBlock","url":"codegen.html#method-AsmBlock-emit","desc":""},
  {"name":"emitLabel","kind":"method","module":"codegen","parent":"AsmBlock","url":"codegen.html#method-AsmBlock-emitLabel","desc":""},
  {"name":"toString","kind":"method","module":"codegen","parent":"AsmBlock","url":"codegen.html#method-AsmBlock-toString","desc":""},
  {"name":"AsmFunction","kind":"class","module":"codegen","parent":null,"url":"codegen.html#class-AsmFunction","desc":"Native Assembly Function representation."},
  {"name":"addBlock","kind":"method","module":"codegen","parent":"AsmFunction","url":"codegen.html#method-AsmFunction-addBlock","desc":""},
  {"name":"toString","kind":"method","module":"codegen","parent":"AsmFunction","url":"codegen.html#method-AsmFunction-toString","desc":""},
  {"name":"NativeCodegen","kind":"class","module":"codegen","parent":null,"url":"codegen.html#class-NativeCodegen","desc":"Native x86-64 System V code generator over the self-hosted SIR SSA representation."},
  {"name":"hasErrors","kind":"method","module":"codegen","parent":"NativeCodegen","url":"codegen.html#method-NativeCodegen-hasErrors","desc":""},
  {"name":"addError","kind":"method","module":"codegen","parent":"NativeCodegen","url":"codegen.html#method-NativeCodegen-addError","desc":""},
  {"name":"allocLabelId","kind":"method","module":"codegen","parent":"NativeCodegen","url":"codegen.html#method-NativeCodegen-allocLabelId","desc":""},
  {"name":"internString","kind":"method","module":"codegen","parent":"NativeCodegen","url":"codegen.html#method-NativeCodegen-internString","desc":""},
  {"name":"escapeAsciz","kind":"method","module":"codegen","parent":"NativeCodegen","url":"codegen.html#method-NativeCodegen-escapeAsciz","desc":""},
  {"name":"getSlot","kind":"method","module":"codegen","parent":"NativeCodegen","url":"codegen.html#method-NativeCodegen-getSlot","desc":""},
  {"name":"generateModule","kind":"method","module":"codegen","parent":"NativeCodegen","url":"codegen.html#method-NativeCodegen-generateModule","desc":""},
  {"name":"generateFunction","kind":"method","module":"codegen","parent":"NativeCodegen","url":"codegen.html#method-NativeCodegen-generateFunction","desc":""},
  {"name":"parseArgList","kind":"method","module":"codegen","parent":"NativeCodegen","url":"codegen.html#method-NativeCodegen-parseArgList","desc":""},
  {"name":"parseValueId","kind":"method","module":"codegen","parent":"NativeCodegen","url":"codegen.html#method-NativeCodegen-parseValueId","desc":""},
  {"name":"emitRuntimeAbort","kind":"method","module":"codegen","parent":"NativeCodegen","url":"codegen.html#method-NativeCodegen-emitRuntimeAbort","desc":""},
  {"name":"lowerInstruction","kind":"method","module":"codegen","parent":"NativeCodegen","url":"codegen.html#method-NativeCodegen-lowerInstruction","desc":""},
  {"name":"lowerTerminator","kind":"method","module":"codegen","parent":"NativeCodegen","url":"codegen.html#method-NativeCodegen-lowerTerminator","desc":""},
  {"name":"concurrency","kind":"module","module":"concurrency","parent":null,"url":"concurrency.html","desc":"Standard Library: Concurrency \u0026 Thread Synchronization Provides Task, Channel, ThreadPool, and Select primitives"},
  {"name":"sleepMs","kind":"function","module":"concurrency","parent":null,"url":"concurrency.html#func-sleepMs","desc":"Blocks the calling thread for the specified duration.\n\n```syntra\nSystem.println(\"Pausing for 500ms.."},
  {"name":"createChannel","kind":"function","module":"concurrency","parent":null,"url":"concurrency.html#func-createChannel","desc":"Creates a FIFO synchronization channel with a bounded 1024-item buffer.\n\nChannels provide thread-saf"},
  {"name":"createThreadPool","kind":"function","module":"concurrency","parent":null,"url":"concurrency.html#func-createThreadPool","desc":"Creates a bounded worker thread pool for parallel CPU-bound compute tasks.\n\nEach pool has a bounded "},
  {"name":"selectChannels","kind":"function","module":"concurrency","parent":null,"url":"concurrency.html#func-selectChannels","desc":"Non-blocking multiplexer over an array of channels.\n\nInspects the provided channels and returns the "},
  {"name":"crypto","kind":"module","module":"crypto","parent":null,"url":"crypto.html","desc":"SHA, HMAC, encoding, entropy, and comparison primitives have runtime-backed paths. Standards compliant: - SHA-256: FIPS "},
  {"name":"Hex","kind":"class","module":"crypto","parent":null,"url":"crypto.html#class-Hex","desc":"High-performance hexadecimal serialization and deserialization utilities.\n\nEncodes raw binary byte arrays into lowercase"},
  {"name":"encode","kind":"method","module":"crypto","parent":"Hex","url":"crypto.html#method-Hex-encode","desc":"Encodes an array of byte values (0-255) into a lowercase hexadecimal string."},
  {"name":"decode","kind":"method","module":"crypto","parent":"Hex","url":"crypto.html#method-Hex-decode","desc":"Decodes a hexadecimal string into an array of integer byte values.\n\nHandles both uppercase (`A-F`) a"},
  {"name":"hexDigit","kind":"method","module":"crypto","parent":"Hex","url":"crypto.html#method-Hex-hexDigit","desc":"Converts an ASCII character code into its corresponding numeric nibble (0-15)."},
  {"name":"Base64","kind":"class","module":"crypto","parent":null,"url":"crypto.html#class-Base64","desc":"RFC 4648 Base64 serialization and deserialization subsystem.\n\nConverts arbitrary binary buffers into URL-safe or standar"},
  {"name":"encode","kind":"method","module":"crypto","parent":"Base64","url":"crypto.html#method-Base64-encode","desc":"Encodes an array of binary bytes into standard RFC 4648 Base64 format with `=` padding."},
  {"name":"encodeString","kind":"method","module":"crypto","parent":"Base64","url":"crypto.html#method-Base64-encodeString","desc":"Encodes an input UTF-8 string into RFC 4648 Base64."},
  {"name":"decode","kind":"method","module":"crypto","parent":"Base64","url":"crypto.html#method-Base64-decode","desc":"Decodes an RFC 4648 Base64 string into an array of integer byte values."},
  {"name":"decodeString","kind":"method","module":"crypto","parent":"Base64","url":"crypto.html#method-Base64-decodeString","desc":"Decodes an RFC 4648 Base64 string directly into a UTF-8 string."},
  {"name":"buildReverseTable","kind":"method","module":"crypto","parent":"Base64","url":"crypto.html#method-Base64-buildReverseTable","desc":"Builds a 256-element reverse lookup table for fast Base64 decoding."},
  {"name":"Sha256","kind":"class","module":"crypto","parent":null,"url":"crypto.html#class-Sha256","desc":"NIST FIPS PUB 180-4 Secure Hash Standard (SHA-256) implementation.\n\nImplements 256-bit cryptographic digest hashing with"},
  {"name":"getK","kind":"method","module":"crypto","parent":"Sha256","url":"crypto.html#method-Sha256-getK","desc":"Returns the 64 round constants from the fractional cube roots of the first 64 prime numbers."},
  {"name":"rotr","kind":"method","module":"crypto","parent":"Sha256","url":"crypto.html#method-Sha256-rotr","desc":"Performs bitwise 32-bit right rotation: `ROTR(x, n)`."},
  {"name":"ch","kind":"method","module":"crypto","parent":"Sha256","url":"crypto.html#method-Sha256-ch","desc":"SHA-256 bitwise choice function: `Ch(x, y, z) = (x \u0026 y) ^ (~x \u0026 z)`."},
  {"name":"maj","kind":"method","module":"crypto","parent":"Sha256","url":"crypto.html#method-Sha256-maj","desc":"SHA-256 majority bitwise function: `Maj(x, y, z) = (x \u0026 y) ^ (x \u0026 z) ^ (y \u0026 z)`."},
  {"name":"sigma0","kind":"method","module":"crypto","parent":"Sha256","url":"crypto.html#method-Sha256-sigma0","desc":"SHA-256 uppercase sigma-0 round function: `ROTR^2(x) ^ ROTR^13(x) ^ ROTR^22(x)`."},
  {"name":"sigma1","kind":"method","module":"crypto","parent":"Sha256","url":"crypto.html#method-Sha256-sigma1","desc":"SHA-256 uppercase sigma-1 round function: `ROTR^6(x) ^ ROTR^11(x) ^ ROTR^25(x)`."},
  {"name":"gamma0","kind":"method","module":"crypto","parent":"Sha256","url":"crypto.html#method-Sha256-gamma0","desc":"SHA-256 lowercase gamma-0 message schedule function: `ROTR^7(x) ^ ROTR^18(x) ^ (x \u003e\u003e 3)`."},
  {"name":"gamma1","kind":"method","module":"crypto","parent":"Sha256","url":"crypto.html#method-Sha256-gamma1","desc":"SHA-256 lowercase gamma-1 message schedule function: `ROTR^17(x) ^ ROTR^19(x) ^ (x \u003e\u003e 10)`."},
  {"name":"digest","kind":"method","module":"crypto","parent":"Sha256","url":"crypto.html#method-Sha256-digest","desc":"Computes the raw 32-byte SHA-256 cryptographic hash of an input byte array."},
  {"name":"hash","kind":"method","module":"crypto","parent":"Sha256","url":"crypto.html#method-Sha256-hash","desc":"Computes the 64-character lowercase hexadecimal SHA-256 digest of a string."},
  {"name":"HmacSha256","kind":"class","module":"crypto","parent":null,"url":"crypto.html#class-HmacSha256","desc":"RFC 2104 HMAC-SHA256 Keyed-Hashing for Message Authentication.\n\nProduces cryptographically validated message authenticat"},
  {"name":"computeBytes","kind":"method","module":"crypto","parent":"HmacSha256","url":"crypto.html#method-HmacSha256-computeBytes","desc":"Computes HMAC-SHA256 over raw binary key and message byte arrays.\n\nHandles key padding and reduction"},
  {"name":"compute","kind":"method","module":"crypto","parent":"HmacSha256","url":"crypto.html#method-HmacSha256-compute","desc":"Computes the 64-character lowercase hex HMAC-SHA256 signature for a string key and message."},
  {"name":"verify","kind":"method","module":"crypto","parent":"HmacSha256","url":"crypto.html#method-HmacSha256-verify","desc":"Verifies an HMAC-SHA256 signature using a best-effort equality check.\nThis API does not guarantee co"},
  {"name":"SecureRandom","kind":"class","module":"crypto","parent":null,"url":"crypto.html#class-SecureRandom","desc":"Cryptographically Secure Pseudorandom Number Generator (CSPRNG).\n\nUses the operating system CSPRNG and fails if the plat"},
  {"name":"bytes","kind":"method","module":"crypto","parent":"SecureRandom","url":"crypto.html#method-SecureRandom-bytes","desc":"Generates bytes from the operating system CSPRNG."},
  {"name":"hex","kind":"method","module":"crypto","parent":"SecureRandom","url":"crypto.html#method-SecureRandom-hex","desc":"Generates a random lowercase hexadecimal string of the requested byte length."},
  {"name":"ConstantTime","kind":"class","module":"crypto","parent":null,"url":"crypto.html#class-ConstantTime","desc":"Legacy comparison and integer-selection helpers.\n\nThese operations do not provide a constant-time execution guarantee. U"},
  {"name":"equals","kind":"method","module":"crypto","parent":"ConstantTime","url":"crypto.html#method-ConstantTime-equals","desc":"Compares two byte arrays for equality."},
  {"name":"equalsHex","kind":"method","module":"crypto","parent":"ConstantTime","url":"crypto.html#method-ConstantTime-equalsHex","desc":"Compares two strings for equality."},
  {"name":"select","kind":"method","module":"crypto","parent":"ConstantTime","url":"crypto.html#method-ConstantTime-select","desc":"Selects `x` when `cond != 0`, otherwise `y`.\nThis ordinary integer selection is not a constant-time "},
  {"name":"Zeroize","kind":"class","module":"crypto","parent":null,"url":"crypto.html#class-Zeroize","desc":"Sensitive Memory Buffer Overwrite Subsystem.\n\nSecurely overwrites cryptographic keys, nonces, and passwords with zeros i"},
  {"name":"wipe","kind":"method","module":"crypto","parent":"Zeroize","url":"crypto.html#method-Zeroize-wipe","desc":"Overwrites all elements of an integer byte buffer with zero values."},
  {"name":"email","kind":"module","module":"email","parent":null,"url":"email.html","desc":"Email composition, MIME serialization, inbound parsing, DKIM canonicalization, verified-TLS SMTP \u0026 authenticated cloud p"},
  {"name":"EmailAddress","kind":"class","module":"email","parent":null,"url":"email.html#class-EmailAddress","desc":"Represents a validated, structured RFC 5322 email address (display name and addr-spec).\n\nHandles formatting and parsing "},
  {"name":"of","kind":"method","module":"email","parent":"EmailAddress","url":"email.html#method-EmailAddress-of","desc":"Constructs an `EmailAddress` with an address and optional display name."},
  {"name":"parse","kind":"method","module":"email","parent":"EmailAddress","url":"email.html#method-EmailAddress-parse","desc":"Parses an RFC 5322 mailbox string into an `EmailAddress` structure.\n\nAccepts `\"Name \u003cemail@domain.co"},
  {"name":"format","kind":"method","module":"email","parent":"EmailAddress","url":"email.html#method-EmailAddress-format","desc":"Formats the address according to RFC 5322 mailbox formatting rules.\n\nIf `name` is present, returns `"},
  {"name":"isValid","kind":"method","module":"email","parent":"EmailAddress","url":"email.html#method-EmailAddress-isValid","desc":"Validates whether the email address format contains a valid local part and domain."},
  {"name":"cleanHeader","kind":"method","module":"email","parent":"EmailAddress","url":"email.html#method-EmailAddress-cleanHeader","desc":"Strips carriage returns (`\\r`) and newlines (`\\n`) from header strings to prevent CRLF injection."},
  {"name":"EmailAttachment","kind":"class","module":"email","parent":null,"url":"email.html#class-EmailAttachment","desc":"Represents an email attachment or embedded inline MIME body part.\n\nSupports binary files (encoded via RFC 4648 Base64) a"},
  {"name":"fromText","kind":"method","module":"email","parent":"EmailAttachment","url":"email.html#method-EmailAttachment-fromText","desc":"Constructs an attachment from a plain text string payload."},
  {"name":"fromBase64","kind":"method","module":"email","parent":"EmailAttachment","url":"email.html#method-EmailAttachment-fromBase64","desc":"Constructs an attachment from a Base64-encoded binary payload."},
  {"name":"inline","kind":"method","module":"email","parent":"EmailAttachment","url":"email.html#method-EmailAttachment-inline","desc":"Constructs an embedded inline image attachment accessible via `\u003cimg src=\"cid:id\"\u003e`."},
  {"name":"size","kind":"method","module":"email","parent":"EmailAttachment","url":"email.html#method-EmailAttachment-size","desc":"Returns the estimated decoded byte length of the attachment content."},
  {"name":"EmailMessage","kind":"class","module":"email","parent":null,"url":"email.html#class-EmailMessage","desc":"Fluent builder and container for composing RFC 5322 email messages.\n\nSupports multiple recipients (`to`, `cc`, `bcc`), `"},
  {"name":"create","kind":"method","module":"email","parent":"EmailMessage","url":"email.html#method-EmailMessage-create","desc":"Instantiates a new, empty `EmailMessage` builder."},
  {"name":"from","kind":"method","module":"email","parent":"EmailMessage","url":"email.html#method-EmailMessage-from","desc":"Sets the `From` sender address and optional display name."},
  {"name":"to","kind":"method","module":"email","parent":"EmailMessage","url":"email.html#method-EmailMessage-to","desc":"Adds a primary recipient (`To`) address."},
  {"name":"toRaw","kind":"method","module":"email","parent":"EmailMessage","url":"email.html#method-EmailMessage-toRaw","desc":"Adds a primary recipient (`To`) from a raw address string."},
  {"name":"cc","kind":"method","module":"email","parent":"EmailMessage","url":"email.html#method-EmailMessage-cc","desc":"Adds a carbon copy (`Cc`) recipient address."},
  {"name":"bcc","kind":"method","module":"email","parent":"EmailMessage","url":"email.html#method-EmailMessage-bcc","desc":"Adds a blind carbon copy (`Bcc`) recipient address."},
  {"name":"replyTo","kind":"method","module":"email","parent":"EmailMessage","url":"email.html#method-EmailMessage-replyTo","desc":"Sets the `Reply-To` address header."},
  {"name":"subject","kind":"method","module":"email","parent":"EmailMessage","url":"email.html#method-EmailMessage-subject","desc":"Sets the email subject line, automatically stripping CRLF to prevent injection attacks."},
  {"name":"text","kind":"method","module":"email","parent":"EmailMessage","url":"email.html#method-EmailMessage-text","desc":"Sets the plain text version of the message body."},
  {"name":"html","kind":"method","module":"email","parent":"EmailMessage","url":"email.html#method-EmailMessage-html","desc":"Sets the HTML formatted version of the message body."},
  {"name":"header","kind":"method","module":"email","parent":"EmailMessage","url":"email.html#method-EmailMessage-header","desc":"Sets a custom email header key and value."},
  {"name":"attach","kind":"method","module":"email","parent":"EmailMessage","url":"email.html#method-EmailMessage-attach","desc":"Attaches an `EmailAttachment` to the message."},
  {"name":"attachText","kind":"method","module":"email","parent":"EmailMessage","url":"email.html#method-EmailMessage-attachText","desc":"Ergonomic shortcut to attach a text file."},
  {"name":"attachBase64","kind":"method","module":"email","parent":"EmailMessage","url":"email.html#method-EmailMessage-attachBase64","desc":"Ergonomic shortcut to attach a Base64-encoded binary file."},
  {"name":"attachInline","kind":"method","module":"email","parent":"EmailMessage","url":"email.html#method-EmailMessage-attachInline","desc":"Ergonomic shortcut to attach an embedded inline image."},
  {"name":"renderHtml","kind":"method","module":"email","parent":"EmailMessage","url":"email.html#method-EmailMessage-renderHtml","desc":"Merges dynamic variables into an HTML template string (`{{key}}` syntax) and assigns it as `html`."},
  {"name":"renderText","kind":"method","module":"email","parent":"EmailMessage","url":"email.html#method-EmailMessage-renderText","desc":"Merges dynamic variables into a plain text template string (`{{key}}` syntax) and assigns it as `tex"},
  {"name":"toMime","kind":"method","module":"email","parent":"EmailMessage","url":"email.html#method-EmailMessage-toMime","desc":"Serializes this email message into complete RFC 5322 MIME wire format."},
  {"name":"interpolateTemplate","kind":"method","module":"email","parent":"EmailMessage","url":"email.html#method-EmailMessage-interpolateTemplate","desc":"Helper utility to substitute `{{key}}` placeholders with values from a map."},
  {"name":"MimeSerializer","kind":"class","module":"email","parent":null,"url":"email.html#class-MimeSerializer","desc":"Serializes structured `EmailMessage` models into RFC 5322 and MIME (RFC 2045/2046) documents.\n\nAutomatically handles `mu"},
  {"name":"serialize","kind":"method","module":"email","parent":"MimeSerializer","url":"email.html#method-MimeSerializer-serialize","desc":"Compiles an `EmailMessage` into an RFC 5322 formatted MIME string."},
  {"name":"encodeHeaderWords","kind":"method","module":"email","parent":"MimeSerializer","url":"email.html#method-MimeSerializer-encodeHeaderWords","desc":"Encodes header text containing non-ASCII or special characters using RFC 2047 `=?UTF-8?B?...?=` word"},
  {"name":"EmailParser","kind":"class","module":"email","parent":null,"url":"email.html#class-EmailParser","desc":"Inbound RFC 5322 and MIME email parser.\n\nDecodes raw `.eml` files or inbound webhooks (from SendGrid, AWS SES, Postmark,"},
  {"name":"parse","kind":"method","module":"email","parent":"EmailParser","url":"email.html#method-EmailParser-parse","desc":"Parses an RFC 5322 / MIME text string into an `EmailMessage` object."},
  {"name":"extractBoundary","kind":"method","module":"email","parent":"EmailParser","url":"email.html#method-EmailParser-extractBoundary","desc":"Extracts the MIME boundary parameter from a `Content-Type` header string."},
  {"name":"parseMultipartBody","kind":"method","module":"email","parent":"EmailParser","url":"email.html#method-EmailParser-parseMultipartBody","desc":"Splits a multipart body by boundary and extracts child parts."},
  {"name":"parseMimePart","kind":"method","module":"email","parent":"EmailParser","url":"email.html#method-EmailParser-parseMimePart","desc":"Processes a single extracted MIME part and updates the message."},
  {"name":"decodeHeaderWords","kind":"method","module":"email","parent":"EmailParser","url":"email.html#method-EmailParser-decodeHeaderWords","desc":"Decodes an RFC 2047 `=?UTF-8?B?...?=` encoded-word string."},
  {"name":"splitLines","kind":"method","module":"email","parent":"EmailParser","url":"email.html#method-EmailParser-splitLines","desc":"Splits a string by newline delimiters (`\\n`)."},
  {"name":"verifyWebhookSignature","kind":"method","module":"email","parent":"EmailParser","url":"email.html#method-EmailParser-verifyWebhookSignature","desc":"Verifies the HMAC-SHA256 signature of an inbound webhook payload.\n\nChecks an inbound webhook HMAC. T"},
  {"name":"DkimConfig","kind":"class","module":"email","parent":null,"url":"email.html#class-DkimConfig","desc":"RFC 6376 DomainKeys Identified Mail (DKIM) Canonicalization and Verification Engine.\n\nImplements `relaxed/relaxed` and `"},
  {"name":"of","kind":"method","module":"email","parent":"DkimConfig","url":"email.html#method-DkimConfig-of","desc":"Constructs a DKIM configuration instance."},
  {"name":"computeBodyHash","kind":"method","module":"email","parent":"DkimConfig","url":"email.html#method-DkimConfig-computeBodyHash","desc":"Computes the cryptographic RFC 6376 SHA-256 body hash (`bh=`) encoded in Base64."},
  {"name":"canonicalizeRelaxedHeader","kind":"method","module":"email","parent":"DkimConfig","url":"email.html#method-DkimConfig-canonicalizeRelaxedHeader","desc":"Canonicalizes a single header field line under relaxed rules (RFC 6376 §3.4.2).\n\nLowercases header n"},
  {"name":"formatHeader","kind":"method","module":"email","parent":"DkimConfig","url":"email.html#method-DkimConfig-formatHeader","desc":"Assembles an RFC 6376 formatted `DKIM-Signature` header value string."},
  {"name":"EmailSendResult","kind":"class","module":"email","parent":null,"url":"email.html#class-EmailSendResult","desc":"Result envelope returned by email transports upon delivery attempt."},
  {"name":"ok","kind":"method","module":"email","parent":"EmailSendResult","url":"email.html#method-EmailSendResult-ok","desc":"Factory for successful delivery result."},
  {"name":"fail","kind":"method","module":"email","parent":"EmailSendResult","url":"email.html#method-EmailSendResult-fail","desc":"Factory for failed delivery result."},
  {"name":"TestInboxTransport","kind":"class","module":"email","parent":null,"url":"email.html#class-TestInboxTransport","desc":"Zero-network, in-memory email test inbox for automated unit testing.\n\nCaptures sent messages in memory, providing inspec"},
  {"name":"create","kind":"method","module":"email","parent":"TestInboxTransport","url":"email.html#method-TestInboxTransport-create","desc":"Constructs an empty `TestInboxTransport`."},
  {"name":"send","kind":"method","module":"email","parent":"TestInboxTransport","url":"email.html#method-TestInboxTransport-send","desc":"Captures the email message into memory and returns success."},
  {"name":"count","kind":"method","module":"email","parent":"TestInboxTransport","url":"email.html#method-TestInboxTransport-count","desc":"Returns the number of captured messages."},
  {"name":"last","kind":"method","module":"email","parent":"TestInboxTransport","url":"email.html#method-TestInboxTransport-last","desc":"Returns the most recently captured email message."},
  {"name":"clear","kind":"method","module":"email","parent":"TestInboxTransport","url":"email.html#method-TestInboxTransport-clear","desc":"Clears all captured emails from the test inbox."},
  {"name":"containsTo","kind":"method","module":"email","parent":"TestInboxTransport","url":"email.html#method-TestInboxTransport-containsTo","desc":"Checks if any captured message was addressed to the specified email address."},
  {"name":"containsSubject","kind":"method","module":"email","parent":"TestInboxTransport","url":"email.html#method-TestInboxTransport-containsSubject","desc":"Checks if any captured message contains the specified substring in its subject."},
  {"name":"SmtpTransport","kind":"class","module":"email","parent":null,"url":"email.html#class-SmtpTransport","desc":"SMTP transport placeholder. SMTP delivery is disabled until this runtime\nprovides verified TLS with STARTTLS/implicit-TL"},
  {"name":"of","kind":"method","module":"email","parent":"SmtpTransport","url":"email.html#method-SmtpTransport-of","desc":"Constructs an `SmtpTransport` instance."},
  {"name":"withCa","kind":"method","module":"email","parent":"SmtpTransport","url":"email.html#method-SmtpTransport-withCa","desc":"Configures a custom CA PEM bundle for verifying private SMTP servers."},
  {"name":"readSmtpResponse","kind":"method","module":"email","parent":"SmtpTransport","url":"email.html#method-SmtpTransport-readSmtpResponse","desc":""},
  {"name":"encodeSaslPlain","kind":"method","module":"email","parent":"SmtpTransport","url":"email.html#method-SmtpTransport-encodeSaslPlain","desc":""},
  {"name":"openVerifiedTlsSession","kind":"method","module":"email","parent":"SmtpTransport","url":"email.html#method-SmtpTransport-openVerifiedTlsSession","desc":""},
  {"name":"dotStuffMime","kind":"method","module":"email","parent":"SmtpTransport","url":"email.html#method-SmtpTransport-dotStuffMime","desc":""},
  {"name":"verify","kind":"method","module":"email","parent":"SmtpTransport","url":"email.html#method-SmtpTransport-verify","desc":"Verifies verified-TLS / STARTTLS handshake and optional SMTP AUTH credentials."},
  {"name":"send","kind":"method","module":"email","parent":"SmtpTransport","url":"email.html#method-SmtpTransport-send","desc":"Sends an `EmailMessage` over a verified TLS SMTP session with bounded retries."},
  {"name":"sendOnce","kind":"method","module":"email","parent":"SmtpTransport","url":"email.html#method-SmtpTransport-sendOnce","desc":"Performs one SMTP delivery transaction over implicit TLS (465) or verified STARTTLS."},
  {"name":"EmailJsonHelper","kind":"class","module":"email","parent":null,"url":"email.html#class-EmailJsonHelper","desc":""},
  {"name":"escape","kind":"method","module":"email","parent":"EmailJsonHelper","url":"email.html#method-EmailJsonHelper-escape","desc":""},
  {"name":"urlEncodeBasic","kind":"method","module":"email","parent":"EmailJsonHelper","url":"email.html#method-EmailJsonHelper-urlEncodeBasic","desc":""},
  {"name":"ResendTransport","kind":"class","module":"email","parent":null,"url":"email.html#class-ResendTransport","desc":"Resend API transport over verified HTTPS with Bearer authorization."},
  {"name":"of","kind":"method","module":"email","parent":"ResendTransport","url":"email.html#method-ResendTransport-of","desc":"Constructs a `ResendTransport`."},
  {"name":"withEndpoint","kind":"method","module":"email","parent":"ResendTransport","url":"email.html#method-ResendTransport-withEndpoint","desc":""},
  {"name":"send","kind":"method","module":"email","parent":"ResendTransport","url":"email.html#method-ResendTransport-send","desc":"Sends an email via the Resend HTTPS API using Bearer authentication."},
  {"name":"SendGridTransport","kind":"class","module":"email","parent":null,"url":"email.html#class-SendGridTransport","desc":"SendGrid API transport over verified HTTPS with Bearer authorization."},
  {"name":"of","kind":"method","module":"email","parent":"SendGridTransport","url":"email.html#method-SendGridTransport-of","desc":"Constructs a `SendGridTransport`."},
  {"name":"withEndpoint","kind":"method","module":"email","parent":"SendGridTransport","url":"email.html#method-SendGridTransport-withEndpoint","desc":""},
  {"name":"send","kind":"method","module":"email","parent":"SendGridTransport","url":"email.html#method-SendGridTransport-send","desc":"Sends an email via the SendGrid HTTPS API using Bearer authentication."},
  {"name":"PostmarkTransport","kind":"class","module":"email","parent":null,"url":"email.html#class-PostmarkTransport","desc":"Postmark API transport over verified HTTPS with `X-Postmark-Server-Token`."},
  {"name":"of","kind":"method","module":"email","parent":"PostmarkTransport","url":"email.html#method-PostmarkTransport-of","desc":"Constructs a `PostmarkTransport`."},
  {"name":"withEndpoint","kind":"method","module":"email","parent":"PostmarkTransport","url":"email.html#method-PostmarkTransport-withEndpoint","desc":""},
  {"name":"send","kind":"method","module":"email","parent":"PostmarkTransport","url":"email.html#method-PostmarkTransport-send","desc":"Sends an email via the Postmark HTTPS API with `X-Postmark-Server-Token`."},
  {"name":"MailgunTransport","kind":"class","module":"email","parent":null,"url":"email.html#class-MailgunTransport","desc":"Mailgun API transport over verified HTTPS with HTTP Basic authentication."},
  {"name":"of","kind":"method","module":"email","parent":"MailgunTransport","url":"email.html#method-MailgunTransport-of","desc":"Constructs a `MailgunTransport`."},
  {"name":"withEndpoint","kind":"method","module":"email","parent":"MailgunTransport","url":"email.html#method-MailgunTransport-withEndpoint","desc":""},
  {"name":"send","kind":"method","module":"email","parent":"MailgunTransport","url":"email.html#method-MailgunTransport-send","desc":"Sends an email via the Mailgun HTTPS API with HTTP Basic authentication."},
  {"name":"file","kind":"module","module":"file","parent":null,"url":"file.html","desc":"Aliases and high-level file utilities."},
  {"name":"File","kind":"namespace","module":"file","parent":null,"url":"file.html#ns-File","desc":"The `File` namespace provides file reading, writing, presence checks,\ndeletion, and size inspection."},
  {"name":"exists","kind":"function","module":"file","parent":"File","url":"file.html#func-File-exists","desc":"Check whether a file exists at the specified path."},
  {"name":"readText","kind":"function","module":"file","parent":"File","url":"file.html#func-File-readText","desc":"Read file content as a UTF-8 string."},
  {"name":"writeText","kind":"function","module":"file","parent":"File","url":"file.html#func-File-writeText","desc":"Write text to a file, replacing existing content."},
  {"name":"appendText","kind":"function","module":"file","parent":"File","url":"file.html#func-File-appendText","desc":"Append text to the end of a file."},
  {"name":"delete","kind":"function","module":"file","parent":"File","url":"file.html#func-File-delete","desc":"Delete a file from disk."},
  {"name":"size","kind":"function","module":"file","parent":"File","url":"file.html#func-File-size","desc":"Get file size in bytes."},
  {"name":"http","kind":"module","module":"http","parent":null,"url":"http.html","desc":"Provides HttpRequest, HttpResponse, HttpServer, and HttpClient Supports HTTP methods: GET, POST, PUT, PATCH, DELETE, OPT"},
  {"name":"HttpRequest","kind":"class","module":"http","parent":null,"url":"http.html#class-HttpRequest","desc":"Represents an incoming or outgoing HTTP/1.1 request message.\n\nEncapsulates the HTTP verb (method), request target URI pa"},
  {"name":"getHeader","kind":"method","module":"http","parent":"HttpRequest","url":"http.html#method-HttpRequest-getHeader","desc":"Retrieves the value of an HTTP header by name.\n\nReturns an empty string `\"\"` if the header is not pr"},
  {"name":"setKeepAlive","kind":"method","module":"http","parent":"HttpRequest","url":"http.html#method-HttpRequest-setKeepAlive","desc":"Sets or clears the HTTP `Connection` keep-alive header."},
  {"name":"isGet","kind":"method","module":"http","parent":"HttpRequest","url":"http.html#method-HttpRequest-isGet","desc":"Returns `true` if this request method is `\"GET\"`."},
  {"name":"isPost","kind":"method","module":"http","parent":"HttpRequest","url":"http.html#method-HttpRequest-isPost","desc":"Returns `true` if this request method is `\"POST\"`."},
  {"name":"isPut","kind":"method","module":"http","parent":"HttpRequest","url":"http.html#method-HttpRequest-isPut","desc":"Returns `true` if this request method is `\"PUT\"`."},
  {"name":"isPatch","kind":"method","module":"http","parent":"HttpRequest","url":"http.html#method-HttpRequest-isPatch","desc":"Returns `true` if this request method is `\"PATCH\"`."},
  {"name":"isDelete","kind":"method","module":"http","parent":"HttpRequest","url":"http.html#method-HttpRequest-isDelete","desc":"Returns `true` if this request method is `\"DELETE\"`."},
  {"name":"isOptions","kind":"method","module":"http","parent":"HttpRequest","url":"http.html#method-HttpRequest-isOptions","desc":"Returns `true` if this request method is `\"OPTIONS\"`."},
  {"name":"isKeepAlive","kind":"method","module":"http","parent":"HttpRequest","url":"http.html#method-HttpRequest-isKeepAlive","desc":"Checks whether the connection should remain open for subsequent requests.\n\nInspects the `Connection`"},
  {"name":"parse","kind":"method","module":"http","parent":"HttpRequest","url":"http.html#method-HttpRequest-parse","desc":"Parses a bounded HTTP/1 request. Duplicate headers, transfer encoding,\ninvalid or oversized Content-"},
  {"name":"HttpResponse","kind":"class","module":"http","parent":null,"url":"http.html#class-HttpResponse","desc":"Represents an HTTP response message sent by an HTTP server or returned by a client.\n\n```syntra\nlet res = HttpResponse.ok"},
  {"name":"getHeader","kind":"method","module":"http","parent":"HttpResponse","url":"http.html#method-HttpResponse-getHeader","desc":"Retrieves an HTTP response header by name.\n\nHeader names are compared case-insensitively, as require"},
  {"name":"setHeader","kind":"method","module":"http","parent":"HttpResponse","url":"http.html#method-HttpResponse-setHeader","desc":"Sets an HTTP response header by name and value."},
  {"name":"setKeepAlive","kind":"method","module":"http","parent":"HttpResponse","url":"http.html#method-HttpResponse-setKeepAlive","desc":"Sets or clears the `Connection` header on the response."},
  {"name":"toHttpString","kind":"method","module":"http","parent":"HttpResponse","url":"http.html#method-HttpResponse-toHttpString","desc":"Serializes this `HttpResponse` into standard RFC 7230 wire format.\n\n```syntra\nlet rawHttp = res.toHt"},
  {"name":"ok","kind":"method","module":"http","parent":"HttpResponse","url":"http.html#method-HttpResponse-ok","desc":"Constructs an `HTTP 200 OK` response with the specified body content."},
  {"name":"created","kind":"method","module":"http","parent":"HttpResponse","url":"http.html#method-HttpResponse-created","desc":"Constructs an `HTTP 201 Created` response."},
  {"name":"noContent","kind":"method","module":"http","parent":"HttpResponse","url":"http.html#method-HttpResponse-noContent","desc":"Constructs an `HTTP 204 No Content` response with an empty body."},
  {"name":"text","kind":"method","module":"http","parent":"HttpResponse","url":"http.html#method-HttpResponse-text","desc":"Constructs an `HTTP 200 OK` response with `text/plain` MIME type."},
  {"name":"json","kind":"method","module":"http","parent":"HttpResponse","url":"http.html#method-HttpResponse-json","desc":"Constructs an `HTTP 200 OK` response with `application/json` MIME type."},
  {"name":"badRequest","kind":"method","module":"http","parent":"HttpResponse","url":"http.html#method-HttpResponse-badRequest","desc":"Constructs an `HTTP 400 Bad Request` error response."},
  {"name":"notFound","kind":"method","module":"http","parent":"HttpResponse","url":"http.html#method-HttpResponse-notFound","desc":"Constructs an `HTTP 404 Not Found` error response."},
  {"name":"methodNotAllowed","kind":"method","module":"http","parent":"HttpResponse","url":"http.html#method-HttpResponse-methodNotAllowed","desc":"Constructs an `HTTP 405 Method Not Allowed` response with the `Allow` header."},
  {"name":"internalServerError","kind":"method","module":"http","parent":"HttpResponse","url":"http.html#method-HttpResponse-internalServerError","desc":"Constructs an `HTTP 500 Internal Server Error` response."},
  {"name":"parse","kind":"method","module":"http","parent":"HttpResponse","url":"http.html#method-HttpResponse-parse","desc":"Parses raw HTTP wire response text into a structured `HttpResponse`."},
  {"name":"HttpServer","kind":"class","module":"http","parent":null,"url":"http.html#class-HttpServer","desc":"A synchronous HTTP server with bounded request handling.\n\nListens on a local TCP port, accepts incoming client connectio"},
  {"name":"listen","kind":"method","module":"http","parent":"HttpServer","url":"http.html#method-HttpServer-listen","desc":"Binds the server to the specified TCP port and starts listening for connections."},
  {"name":"accept","kind":"method","module":"http","parent":"HttpServer","url":"http.html#method-HttpServer-accept","desc":"Accepts the next incoming client TCP connection.\n\nBlocks until a client connection arrives."},
  {"name":"send","kind":"method","module":"http","parent":"HttpServer","url":"http.html#method-HttpServer-send","desc":"Sends an `HttpResponse` to a client stream without closing the connection.\n\nSuitable for persistent "},
  {"name":"sendResponse","kind":"method","module":"http","parent":"HttpServer","url":"http.html#method-HttpServer-sendResponse","desc":"Sends an `HttpResponse` and immediately terminates the client connection.\nSets `Connection: close` o"},
  {"name":"closeClient","kind":"method","module":"http","parent":"HttpServer","url":"http.html#method-HttpServer-closeClient","desc":"Closes a client stream socket."},
  {"name":"close","kind":"method","module":"http","parent":"HttpServer","url":"http.html#method-HttpServer-close","desc":"Closes the server listening socket and halts new incoming connections."},
  {"name":"serveReactor","kind":"method","module":"http","parent":"HttpServer","url":"http.html#method-HttpServer-serveReactor","desc":"Runs the limited macOS native reactor demo. Other targets return unsupported."},
  {"name":"HttpClient","kind":"class","module":"http","parent":null,"url":"http.html#class-HttpClient","desc":"Synchronous HTTP/HTTPS client utility for making outgoing requests.\nUses plain TCP for explicit non-443 HTTP requests an"},
  {"name":"validateHeaderSegment","kind":"method","module":"http","parent":"HttpClient","url":"http.html#method-HttpClient-validateHeaderSegment","desc":""},
  {"name":"executeOnStreamWithHeaders","kind":"method","module":"http","parent":"HttpClient","url":"http.html#method-HttpClient-executeOnStreamWithHeaders","desc":""},
  {"name":"executeOnStream","kind":"method","module":"http","parent":"HttpClient","url":"http.html#method-HttpClient-executeOnStream","desc":""},
  {"name":"requestWithHeaders","kind":"method","module":"http","parent":"HttpClient","url":"http.html#method-HttpClient-requestWithHeaders","desc":""},
  {"name":"request","kind":"method","module":"http","parent":"HttpClient","url":"http.html#method-HttpClient-request","desc":""},
  {"name":"requestTlsWithHeaders","kind":"method","module":"http","parent":"HttpClient","url":"http.html#method-HttpClient-requestTlsWithHeaders","desc":"Executes an HTTPS request with custom headers and verified TLS certificate and hostname validation."},
  {"name":"requestTlsWithCaHeaders","kind":"method","module":"http","parent":"HttpClient","url":"http.html#method-HttpClient-requestTlsWithCaHeaders","desc":"Executes an HTTPS request with custom headers verifying against a custom PEM CA bundle."},
  {"name":"requestTls","kind":"method","module":"http","parent":"HttpClient","url":"http.html#method-HttpClient-requestTls","desc":"Executes an HTTPS request with verified TLS certificate and hostname validation."},
  {"name":"requestTlsWithCa","kind":"method","module":"http","parent":"HttpClient","url":"http.html#method-HttpClient-requestTlsWithCa","desc":"Executes an HTTPS request verifying the peer certificate chain against a custom PEM CA bundle."},
  {"name":"postTlsWithHeaders","kind":"method","module":"http","parent":"HttpClient","url":"http.html#method-HttpClient-postTlsWithHeaders","desc":"Performs an HTTP POST with verified TLS and custom headers on any port."},
  {"name":"get","kind":"method","module":"http","parent":"HttpClient","url":"http.html#method-HttpClient-get","desc":"Performs an HTTP GET request (upgrading to verified TLS on port 443)."},
  {"name":"getTls","kind":"method","module":"http","parent":"HttpClient","url":"http.html#method-HttpClient-getTls","desc":"Performs an HTTPS GET request with verified TLS on any port."},
  {"name":"post","kind":"method","module":"http","parent":"HttpClient","url":"http.html#method-HttpClient-post","desc":"Performs an HTTP POST request (upgrading to verified TLS on port 443)."},
  {"name":"postTls","kind":"method","module":"http","parent":"HttpClient","url":"http.html#method-HttpClient-postTls","desc":"Performs an HTTPS POST request with verified TLS on any port."},
  {"name":"put","kind":"method","module":"http","parent":"HttpClient","url":"http.html#method-HttpClient-put","desc":"Performs an HTTP PUT request."},
  {"name":"patch","kind":"method","module":"http","parent":"HttpClient","url":"http.html#method-HttpClient-patch","desc":"Performs an HTTP PATCH request."},
  {"name":"delete","kind":"method","module":"http","parent":"HttpClient","url":"http.html#method-HttpClient-delete","desc":"Performs an HTTP DELETE request without body."},
  {"name":"deleteWithBody","kind":"method","module":"http","parent":"HttpClient","url":"http.html#method-HttpClient-deleteWithBody","desc":"Performs an HTTP DELETE request with payload body."},
  {"name":"options","kind":"method","module":"http","parent":"HttpClient","url":"http.html#method-HttpClient-options","desc":"Performs an HTTP OPTIONS request."},
  {"name":"io","kind":"module","module":"io","parent":null,"url":"io.html","desc":"Provides standard file and stream operations."},
  {"name":"fileExists","kind":"function","module":"io","parent":null,"url":"io.html#func-fileExists","desc":"Check whether a file or directory exists on the filesystem at the given path.\n\nPerforms a non-throwi"},
  {"name":"readFile","kind":"function","module":"io","parent":null,"url":"io.html#func-readFile","desc":"Reads the entire contents of a file into a UTF-8 string.\n\nOpens the target file in read-only mode an"},
  {"name":"writeFile","kind":"function","module":"io","parent":null,"url":"io.html#func-writeFile","desc":"Writes string text contents to a target file on disk.\n\nIf the file already exists, it is truncated a"},
  {"name":"appendFile","kind":"function","module":"io","parent":null,"url":"io.html#func-appendFile","desc":"Appends string text contents to the end of a file on disk.\n\nIf the file does not exist, it is create"},
  {"name":"deleteFile","kind":"function","module":"io","parent":null,"url":"io.html#func-deleteFile","desc":"Deletes a file from the filesystem.\n\nPermanently unlinks the target file path.\n\n```syntra\nif (fileEx"},
  {"name":"fileSize","kind":"function","module":"io","parent":null,"url":"io.html#func-fileSize","desc":"Retrieves the size of a file in bytes.\n\nReturns `-1` if the file does not exist or metadata cannot b"},
  {"name":"json","kind":"module","module":"json","parent":null,"url":"json.html","desc":"Native JSON serialization and deserialization"},
  {"name":"JsonHelper","kind":"class","module":"json","parent":null,"url":"json.html#class-JsonHelper","desc":"Helper utilities for JSON serialization and parsing of Syntra objects,\narrays, and key-value maps.\n\nBuilt on top of the "},
  {"name":"parseMap","kind":"method","module":"json","parent":"JsonHelper","url":"json.html#method-JsonHelper-parseMap","desc":"Parses a JSON formatted string into a Syntra Map representation.\n\n```syntra\nstring raw = \"{\\\"host\\\":"},
  {"name":"stringifyMap","kind":"method","module":"json","parent":"JsonHelper","url":"json.html#method-JsonHelper-stringifyMap","desc":"Serializes a Syntra key-value map into a compact JSON string.\n\n```syntra\nMap\u003cstring, string\u003e map = n"},
  {"name":"loader","kind":"module","module":"loader","parent":null,"url":"loader.html","desc":"Provides recursive multi-file dependency resolution, AST splicing, canonical circular dependency prevention, containment"},
  {"name":"ModuleLoader","kind":"class","module":"loader","parent":null,"url":"loader.html#class-ModuleLoader","desc":"Pure Syntra Module Loader \u0026 Dependency Resolver.\n\nResolves and loads multi-file Syntra packages recursively, parsing imp"},
  {"name":"hasErrors","kind":"method","module":"loader","parent":"ModuleLoader","url":"loader.html#method-ModuleLoader-hasErrors","desc":"Checks whether any module resolution or parse errors occurred."},
  {"name":"addError","kind":"method","module":"loader","parent":"ModuleLoader","url":"loader.html#method-ModuleLoader-addError","desc":"Records a fatal loader diagnostic."},
  {"name":"addSearchPath","kind":"method","module":"loader","parent":"ModuleLoader","url":"loader.html#method-ModuleLoader-addSearchPath","desc":"Registers an additional directory search path for module resolution."},
  {"name":"normalizePath","kind":"method","module":"loader","parent":"ModuleLoader","url":"loader.html#method-ModuleLoader-normalizePath","desc":"Lexical normalization collapsing `.` and `..` segments and converting `\\` to `/`."},
  {"name":"canonicalizeFile","kind":"method","module":"loader","parent":"ModuleLoader","url":"loader.html#method-ModuleLoader-canonicalizeFile","desc":"Resolves an existing file path to its OS-canonical path (resolving symlinks and dot segments)."},
  {"name":"isUnderDir","kind":"method","module":"loader","parent":"ModuleLoader","url":"loader.html#method-ModuleLoader-isUnderDir","desc":"Checks whether `canonicalTarget` resides inside `canonicalRoot`."},
  {"name":"initAllowedRoots","kind":"method","module":"loader","parent":"ModuleLoader","url":"loader.html#method-ModuleLoader-initAllowedRoots","desc":"Initializes the allowed containment roots for a `loadProgram` invocation."},
  {"name":"isAllowedImportTarget","kind":"method","module":"loader","parent":"ModuleLoader","url":"loader.html#method-ModuleLoader-isAllowedImportTarget","desc":"Verifies that an imported canonical path stays within the project root or configured module roots."},
  {"name":"isLoaded","kind":"method","module":"loader","parent":"ModuleLoader","url":"loader.html#method-ModuleLoader-isLoaded","desc":"Checks whether a given canonical module file path has already been processed."},
  {"name":"markLoaded","kind":"method","module":"loader","parent":"ModuleLoader","url":"loader.html#method-ModuleLoader-markLoaded","desc":"Marks a canonical module file path as loaded to guard against circular import loops."},
  {"name":"getParentDir","kind":"method","module":"loader","parent":"ModuleLoader","url":"loader.html#method-ModuleLoader-getParentDir","desc":"Computes the directory path enclosing a given file path."},
  {"name":"joinPath","kind":"method","module":"loader","parent":"ModuleLoader","url":"loader.html#method-ModuleLoader-joinPath","desc":"Joins a parent directory path and a relative child path and normalizes dot segments."},
  {"name":"extractModuleName","kind":"method","module":"loader","parent":"ModuleLoader","url":"loader.html#method-ModuleLoader-extractModuleName","desc":"Extracts the canonical module identifier name from an import path string."},
  {"name":"findModuleFile","kind":"method","module":"loader","parent":"ModuleLoader","url":"loader.html#method-ModuleLoader-findModuleFile","desc":"Locates an import file on the filesystem relative to the importing file or search paths."},
  {"name":"parseSingleFile","kind":"method","module":"loader","parent":"ModuleLoader","url":"loader.html#method-ModuleLoader-parseSingleFile","desc":"Parses a single source file and records any lexical or syntax diagnostics into `this.errors`."},
  {"name":"loadModuleRecursive","kind":"method","module":"loader","parent":"ModuleLoader","url":"loader.html#method-ModuleLoader-loadModuleRecursive","desc":"Recursively parses an imported module file, canonicalizing before cycle checks and failing closed on"},
  {"name":"loadProgram","kind":"method","module":"loader","parent":"ModuleLoader","url":"loader.html#method-ModuleLoader-loadProgram","desc":"Loads the root Syntra program and recursively resolves, parses, and splices all imported modules int"},
  {"name":"map","kind":"module","module":"map","parent":null,"url":"map.html","desc":"Key-Value dictionary data structure"},
  {"name":"MapEntry","kind":"class","module":"map","parent":null,"url":"map.html#class-MapEntry","desc":"Generic key-value pair container representing an entry in a `Map`.\nNative `Map\u003cstring, V\u003e` requires `string` keys (primi"},
  {"name":"getKey","kind":"method","module":"map","parent":"MapEntry","url":"map.html#method-MapEntry-getKey","desc":"Retrieves the entry's key."},
  {"name":"getValue","kind":"method","module":"map","parent":"MapEntry","url":"map.html#method-MapEntry-getValue","desc":"Retrieves the entry's value."},
  {"name":"net","kind":"module","module":"net","parent":null,"url":"net.html","desc":"Provides socket-level networking primitives (TcpListener, TcpStream)"},
  {"name":"listen","kind":"function","module":"net","parent":null,"url":"net.html#func-listen","desc":"Binds a TCP listener socket to the specified local port.\n\nListens for incoming TCP connections on al"},
  {"name":"connect","kind":"function","module":"net","parent":null,"url":"net.html#func-connect","desc":"Establishes an active outgoing TCP stream connection to `host:port`.\n\nPerforms DNS resolution and in"},
  {"name":"serveHttpReactor","kind":"function","module":"net","parent":null,"url":"net.html#func-serveHttpReactor","desc":"Runs the limited macOS native HTTP reactor demo. Other targets return an\nexplicit unsupported-platfo"},
  {"name":"sir","kind":"module","module":"sir","parent":null,"url":"sir.html","desc":"Conforms to Specification 03: SIR-001 - SIR-032. Implements SSA Intermediate Representation generation, block branching,"},
  {"name":"SirValue","kind":"class","module":"sir","parent":null,"url":"sir.html#class-SirValue","desc":"SSA Value Identifier (e.g. `v0`, `v1`, `v2`)."},
  {"name":"toString","kind":"method","module":"sir","parent":"SirValue","url":"sir.html#method-SirValue-toString","desc":""},
  {"name":"SirInstruction","kind":"class","module":"sir","parent":null,"url":"sir.html#class-SirInstruction","desc":"Low-level Static Single Assignment (SSA) instruction in SIR."},
  {"name":"toString","kind":"method","module":"sir","parent":"SirInstruction","url":"sir.html#method-SirInstruction-toString","desc":""},
  {"name":"SirTerminator","kind":"class","module":"sir","parent":null,"url":"sir.html#class-SirTerminator","desc":"Basic block control-flow terminator instruction."},
  {"name":"toString","kind":"method","module":"sir","parent":"SirTerminator","url":"sir.html#method-SirTerminator-toString","desc":""},
  {"name":"SirBlock","kind":"class","module":"sir","parent":null,"url":"sir.html#class-SirBlock","desc":"Basic Block in the SSA control-flow graph (CFG)."},
  {"name":"addInstruction","kind":"method","module":"sir","parent":"SirBlock","url":"sir.html#method-SirBlock-addInstruction","desc":""},
  {"name":"setTerminator","kind":"method","module":"sir","parent":"SirBlock","url":"sir.html#method-SirBlock-setTerminator","desc":""},
  {"name":"toString","kind":"method","module":"sir","parent":"SirBlock","url":"sir.html#method-SirBlock-toString","desc":""},
  {"name":"SirFunction","kind":"class","module":"sir","parent":null,"url":"sir.html#class-SirFunction","desc":"Lowered SIR SSA Function representation."},
  {"name":"addParam","kind":"method","module":"sir","parent":"SirFunction","url":"sir.html#method-SirFunction-addParam","desc":""},
  {"name":"addBlock","kind":"method","module":"sir","parent":"SirFunction","url":"sir.html#method-SirFunction-addBlock","desc":""},
  {"name":"toString","kind":"method","module":"sir","parent":"SirFunction","url":"sir.html#method-SirFunction-toString","desc":""},
  {"name":"SirModule","kind":"class","module":"sir","parent":null,"url":"sir.html#class-SirModule","desc":"Top-level compilation module containing SSA functions."},
  {"name":"addFunction","kind":"method","module":"sir","parent":"SirModule","url":"sir.html#method-SirModule-addFunction","desc":""},
  {"name":"toString","kind":"method","module":"sir","parent":"SirModule","url":"sir.html#method-SirModule-toString","desc":""},
  {"name":"SsaVar","kind":"class","module":"sir","parent":null,"url":"sir.html#class-SsaVar","desc":"Variable-to-SSA register mapping binding."},
  {"name":"SirLowering","kind":"class","module":"sir","parent":null,"url":"sir.html#class-SirLowering","desc":"SIR Lowering Engine: converts type-checked AST nodes to SSA SIR modules."},
  {"name":"hasErrors","kind":"method","module":"sir","parent":"SirLowering","url":"sir.html#method-SirLowering-hasErrors","desc":""},
  {"name":"addError","kind":"method","module":"sir","parent":"SirLowering","url":"sir.html#method-SirLowering-addError","desc":""},
  {"name":"newValue","kind":"method","module":"sir","parent":"SirLowering","url":"sir.html#method-SirLowering-newValue","desc":""},
  {"name":"newBlock","kind":"method","module":"sir","parent":"SirLowering","url":"sir.html#method-SirLowering-newBlock","desc":""},
  {"name":"bindVar","kind":"method","module":"sir","parent":"SirLowering","url":"sir.html#method-SirLowering-bindVar","desc":""},
  {"name":"lookupVar","kind":"method","module":"sir","parent":"SirLowering","url":"sir.html#method-SirLowering-lookupVar","desc":""},
  {"name":"emit","kind":"method","module":"sir","parent":"SirLowering","url":"sir.html#method-SirLowering-emit","desc":""},
  {"name":"lowerProgram","kind":"method","module":"sir","parent":"SirLowering","url":"sir.html#method-SirLowering-lowerProgram","desc":""},
  {"name":"lowerFunction","kind":"method","module":"sir","parent":"SirLowering","url":"sir.html#method-SirLowering-lowerFunction","desc":""},
  {"name":"lowerClass","kind":"method","module":"sir","parent":"SirLowering","url":"sir.html#method-SirLowering-lowerClass","desc":"Lowers class constructor (`ClassName_new` with heap allocation + field init) and methods."},
  {"name":"lowerBlock","kind":"method","module":"sir","parent":"SirLowering","url":"sir.html#method-SirLowering-lowerBlock","desc":""},
  {"name":"lowerBranchBody","kind":"method","module":"sir","parent":"SirLowering","url":"sir.html#method-SirLowering-lowerBranchBody","desc":""},
  {"name":"lowerStatement","kind":"method","module":"sir","parent":"SirLowering","url":"sir.html#method-SirLowering-lowerStatement","desc":""},
  {"name":"lowerIfStmt","kind":"method","module":"sir","parent":"SirLowering","url":"sir.html#method-SirLowering-lowerIfStmt","desc":""},
  {"name":"lowerWhileStmt","kind":"method","module":"sir","parent":"SirLowering","url":"sir.html#method-SirLowering-lowerWhileStmt","desc":""},
  {"name":"lowerExpression","kind":"method","module":"sir","parent":"SirLowering","url":"sir.html#method-SirLowering-lowerExpression","desc":""},
  {"name":"syntax","kind":"module","module":"syntax","parent":null,"url":"syntax.html","desc":"Experimental Syntra source for lexer, AST, and recursive-descent parser components."},
  {"name":"Span","kind":"class","module":"syntax","parent":null,"url":"syntax.html#class-Span","desc":"Source code location span tracking byte offsets, 1-based line, and 1-based column coordinates.\n\nAttached to tokens, AST "},
  {"name":"toString","kind":"method","module":"syntax","parent":"Span","url":"syntax.html#method-Span-toString","desc":"Formats the span as a standard line:column position string."},
  {"name":"Token","kind":"class","module":"syntax","parent":null,"url":"syntax.html#class-Token","desc":"Lexical token produced by the Syntra Lexer.\n\nEncapsulates token classification kind, matched text slice, and precise sou"},
  {"name":"toString","kind":"method","module":"syntax","parent":"Token","url":"syntax.html#method-Token-toString","desc":"Serializes token debugging information."},
  {"name":"AstNode","kind":"class","module":"syntax","parent":null,"url":"syntax.html#class-AstNode","desc":"Abstract Syntax Tree (AST) node allocated within an Arena memory domain.\n\nRepresents syntactical constructs (Programs, F"},
  {"name":"addChild","kind":"method","module":"syntax","parent":"AstNode","url":"syntax.html#method-AstNode-addChild","desc":"Appends a child AST node to this node's children list."},
  {"name":"childCount","kind":"method","module":"syntax","parent":"AstNode","url":"syntax.html#method-AstNode-childCount","desc":"Returns the total number of child nodes."},
  {"name":"getChild","kind":"method","module":"syntax","parent":"AstNode","url":"syntax.html#method-AstNode-getChild","desc":"Retrieves the child AST node at index `i`."},
  {"name":"hasChildren","kind":"method","module":"syntax","parent":"AstNode","url":"syntax.html#method-AstNode-hasChildren","desc":"Checks if this node contains at least one child node."},
  {"name":"printTree","kind":"method","module":"syntax","parent":"AstNode","url":"syntax.html#method-AstNode-printTree","desc":"Formats the AST sub-tree into an indented S-expression string."},
  {"name":"toSExpr","kind":"method","module":"syntax","parent":"AstNode","url":"syntax.html#method-AstNode-toSExpr","desc":"Serializes the entire AST tree into a multi-line S-expression string."},
  {"name":"Lexer","kind":"class","module":"syntax","parent":null,"url":"syntax.html#class-Lexer","desc":"High-performance Syntra Lexer.\n\nScans UTF-8 source text and produces a linear stream of strongly typed tokens.\nHandles c"},
  {"name":"hasErrors","kind":"method","module":"syntax","parent":"Lexer","url":"syntax.html#method-Lexer-hasErrors","desc":"Checks whether any lexical errors were recorded."},
  {"name":"isEof","kind":"method","module":"syntax","parent":"Lexer","url":"syntax.html#method-Lexer-isEof","desc":"Checks if the scanner cursor has reached or passed the end of the source."},
  {"name":"peek","kind":"method","module":"syntax","parent":"Lexer","url":"syntax.html#method-Lexer-peek","desc":"Peeks at the current character code without consuming it."},
  {"name":"peekAhead","kind":"method","module":"syntax","parent":"Lexer","url":"syntax.html#method-Lexer-peekAhead","desc":"Peeks ahead by `offset` characters from the current position."},
  {"name":"advance","kind":"method","module":"syntax","parent":"Lexer","url":"syntax.html#method-Lexer-advance","desc":"Consumes and returns the current character, advancing line and column counters."},
  {"name":"skipWhitespaceAndComments","kind":"method","module":"syntax","parent":"Lexer","url":"syntax.html#method-Lexer-skipWhitespaceAndComments","desc":"Skips whitespace characters (spaces, tabs, newlines) and single/multi-line comments."},
  {"name":"lexNumber","kind":"method","module":"syntax","parent":"Lexer","url":"syntax.html#method-Lexer-lexNumber","desc":"Scans a sequence of decimal digits into an `IntLit` token."},
  {"name":"lexString","kind":"method","module":"syntax","parent":"Lexer","url":"syntax.html#method-Lexer-lexString","desc":"Scans a quoted string literal and processes escape sequences (`\\n`, `\\t`, `\\r`, `\\\"`, `\\\\`)."},
  {"name":"lexIdentifier","kind":"method","module":"syntax","parent":"Lexer","url":"syntax.html#method-Lexer-lexIdentifier","desc":"Scans an identifier or keyword sequence into the appropriate keyword token or `Identifier`."},
  {"name":"nextToken","kind":"method","module":"syntax","parent":"Lexer","url":"syntax.html#method-Lexer-nextToken","desc":"Scans and returns the next token from the character stream."},
  {"name":"tokenize","kind":"method","module":"syntax","parent":"Lexer","url":"syntax.html#method-Lexer-tokenize","desc":"Tokenizes the entire source buffer until EOF into an array of tokens."},
  {"name":"Parser","kind":"class","module":"syntax","parent":null,"url":"syntax.html#class-Parser","desc":"Recursive-Descent Parser allocating AST nodes in an Arena Memory Domain.\n\nImplements standard precedence climbing for ex"},
  {"name":"hasErrors","kind":"method","module":"syntax","parent":"Parser","url":"syntax.html#method-Parser-hasErrors","desc":"Checks whether any syntax errors were recorded."},
  {"name":"addError","kind":"method","module":"syntax","parent":"Parser","url":"syntax.html#method-Parser-addError","desc":"Records and prints a parser diagnostic error."},
  {"name":"allocNode","kind":"method","module":"syntax","parent":"Parser","url":"syntax.html#method-Parser-allocNode","desc":"Allocates an AST node directly in the attached memory arena."},
  {"name":"isEof","kind":"method","module":"syntax","parent":"Parser","url":"syntax.html#method-Parser-isEof","desc":"Checks if the parser cursor is past the end of tokens or at the `EOF` token."},
  {"name":"peek","kind":"method","module":"syntax","parent":"Parser","url":"syntax.html#method-Parser-peek","desc":"Peeks at the current token without consuming it."},
  {"name":"peekKind","kind":"method","module":"syntax","parent":"Parser","url":"syntax.html#method-Parser-peekKind","desc":"Returns the kind tag of the current token."},
  {"name":"advance","kind":"method","module":"syntax","parent":"Parser","url":"syntax.html#method-Parser-advance","desc":"Consumes and returns the current token, advancing the cursor."},
  {"name":"check","kind":"method","module":"syntax","parent":"Parser","url":"syntax.html#method-Parser-check","desc":"Checks whether the current token matches the specified kind without consuming it."},
  {"name":"matchToken","kind":"method","module":"syntax","parent":"Parser","url":"syntax.html#method-Parser-matchToken","desc":"Consumes the current token if it matches `kind`."},
  {"name":"consume","kind":"method","module":"syntax","parent":"Parser","url":"syntax.html#method-Parser-consume","desc":"Asserts that the current token matches `kind` and consumes it, emitting an error otherwise."},
  {"name":"parseExpression","kind":"method","module":"syntax","parent":"Parser","url":"syntax.html#method-Parser-parseExpression","desc":"Parses an expression starting at the lowest precedence level (assignments)."},
  {"name":"parseAssignment","kind":"method","module":"syntax","parent":"Parser","url":"syntax.html#method-Parser-parseAssignment","desc":"Parses assignment expressions (`a = b = c`)."},
  {"name":"parseLogicalOr","kind":"method","module":"syntax","parent":"Parser","url":"syntax.html#method-Parser-parseLogicalOr","desc":"Parses logical OR expressions (`||`)."},
  {"name":"parseLogicalAnd","kind":"method","module":"syntax","parent":"Parser","url":"syntax.html#method-Parser-parseLogicalAnd","desc":"Parses logical AND expressions (`\u0026\u0026`)."},
  {"name":"parseEquality","kind":"method","module":"syntax","parent":"Parser","url":"syntax.html#method-Parser-parseEquality","desc":"Parses equality expressions (`==`, `!=`)."},
  {"name":"parseComparison","kind":"method","module":"syntax","parent":"Parser","url":"syntax.html#method-Parser-parseComparison","desc":"Parses relational comparisons (`\u003c`, `\u003c=`, `\u003e`, `\u003e=`)."},
  {"name":"parseTerm","kind":"method","module":"syntax","parent":"Parser","url":"syntax.html#method-Parser-parseTerm","desc":"Parses additive binary operations (`+`, `-`)."},
  {"name":"parseFactor","kind":"method","module":"syntax","parent":"Parser","url":"syntax.html#method-Parser-parseFactor","desc":"Parses multiplicative binary operations (`*`, `/`, `%`)."},
  {"name":"parseUnary","kind":"method","module":"syntax","parent":"Parser","url":"syntax.html#method-Parser-parseUnary","desc":"Parses prefix unary operations (`!`, `-`)."},
  {"name":"parsePostfix","kind":"method","module":"syntax","parent":"Parser","url":"syntax.html#method-Parser-parsePostfix","desc":"Parses postfix operations: method/function calls `()`, field access `.`, and array indexing `[]`."},
  {"name":"parsePrimary","kind":"method","module":"syntax","parent":"Parser","url":"syntax.html#method-Parser-parsePrimary","desc":"Parses primary atomic expressions (literals, identifiers, `this`, `new`, grouping, array literals)."},
  {"name":"parseStatement","kind":"method","module":"syntax","parent":"Parser","url":"syntax.html#method-Parser-parseStatement","desc":"Dispatches statement parsing (imports, namespaces, variable declarations, control flow, blocks, expr"},
  {"name":"parseVarDecl","kind":"method","module":"syntax","parent":"Parser","url":"syntax.html#method-Parser-parseVarDecl","desc":"Parses a variable declaration statement (`int x = 42;`)."},
  {"name":"parseIfStatement","kind":"method","module":"syntax","parent":"Parser","url":"syntax.html#method-Parser-parseIfStatement","desc":"Parses an `if-else` conditional statement."},
  {"name":"parseWhileStatement","kind":"method","module":"syntax","parent":"Parser","url":"syntax.html#method-Parser-parseWhileStatement","desc":"Parses a `while` loop statement."},
  {"name":"parseImportDecl","kind":"method","module":"syntax","parent":"Parser","url":"syntax.html#method-Parser-parseImportDecl","desc":"Parses an `import` statement declaration (`import \"std.http\";`)."},
  {"name":"parseNamespaceDecl","kind":"method","module":"syntax","parent":"Parser","url":"syntax.html#method-Parser-parseNamespaceDecl","desc":"Parses a `namespace Name { ... }` block declaration."},
  {"name":"parseReturnStatement","kind":"method","module":"syntax","parent":"Parser","url":"syntax.html#method-Parser-parseReturnStatement","desc":"Parses a `return` statement (`return expr;` or `return;`)."},
  {"name":"parseBlock","kind":"method","module":"syntax","parent":"Parser","url":"syntax.html#method-Parser-parseBlock","desc":"Parses a curly-brace delimited statement block `{ stmt1; stmt2; }`."},
  {"name":"parseFunctionDecl","kind":"method","module":"syntax","parent":"Parser","url":"syntax.html#method-Parser-parseFunctionDecl","desc":"Parses a function declaration (`func name(params): returnType { body }`)."},
  {"name":"parseClassDecl","kind":"method","module":"syntax","parent":"Parser","url":"syntax.html#method-Parser-parseClassDecl","desc":"Parses a class declaration with fields, constructor, and methods (`class Name { ... }`)."},
  {"name":"parseProgram","kind":"method","module":"syntax","parent":"Parser","url":"syntax.html#method-Parser-parseProgram","desc":"Parses a complete compilation unit into a `Program` AST root node.\n\nConsumes tokens until EOF, parsi"},
  {"name":"system","kind":"module","module":"system","parent":null,"url":"system.html","desc":"Provides command-line arguments, environment variables, time, and exit controls."},
  {"name":"System","kind":"namespace","module":"system","parent":null,"url":"system.html#ns-System","desc":"The `System` namespace provides foundational operating system primitives,\nprocess lifecycle manageme"},
  {"name":"args","kind":"function","module":"system","parent":"System","url":"system.html#func-System-args","desc":"Retrieves the array of command-line arguments passed to the program upon invocation.\n\nThe first entr"},
  {"name":"println","kind":"function","module":"system","parent":"System","url":"system.html#func-System-println","desc":"Prints a message to standard output (`stdout`) followed by an operating system newline.\n\n```syntra\nS"},
  {"name":"print","kind":"function","module":"system","parent":"System","url":"system.html#func-System-print","desc":"Prints a message to standard output (`stdout`) without appending a trailing newline.\n\nUseful for pro"},
  {"name":"exit","kind":"function","module":"system","parent":"System","url":"system.html#func-System-exit","desc":"Terminates the calling process immediately with the specified exit code.\n\nConventionally, an exit co"},
  {"name":"getEnv","kind":"function","module":"system","parent":"System","url":"system.html#func-System-getEnv","desc":"Reads an environment variable by name from the current process environment.\n\nIf the environment vari"},
  {"name":"timeMs","kind":"function","module":"system","parent":"System","url":"system.html#func-System-timeMs","desc":"Returns the current Unix epoch time in milliseconds.\n\nReturns a wall-clock timestamp. The system clo"},
  {"name":"monotonicMs","kind":"function","module":"system","parent":"System","url":"system.html#func-System-monotonicMs","desc":"Returns milliseconds from an unspecified monotonic clock origin.\nUse differences between readings to"},
  {"name":"exec","kind":"function","module":"system","parent":"System","url":"system.html#func-System-exec","desc":"Spawns a subshell process executing the specified command and returns its termination exit code.\n\nBl"},
  {"name":"execArgs","kind":"function","module":"system","parent":"System","url":"system.html#func-System-execArgs","desc":"Runs a program directly with separate arguments and no shell parsing.\n\nUse this API when any argumen"},
  {"name":"free","kind":"function","module":"system","parent":"System","url":"system.html#func-System-free","desc":"Frees or recycles the allocated memory of an object or dynamic string."},
  {"name":"web","kind":"module","module":"web","parent":null,"url":"web.html","desc":"Synchronous HTTP microframework, Radix Router, OpenAPI 3.0 specification generator, and embedded Swagger UI interactive "},
  {"name":"UrlDecodeResult","kind":"class","module":"web","parent":null,"url":"web.html#class-UrlDecodeResult","desc":"Outcome of RFC 3986 / RFC 3629 UTF-8 percent-decoding on a URL component."},
  {"name":"UrlCodec","kind":"class","module":"web","parent":null,"url":"web.html#class-UrlCodec","desc":"Standards-compliant, bounded URL percent-decoder.\nPath segments decode after `/` splitting with `plusAsSpace = false` so"},
  {"name":"hexDigit","kind":"method","module":"web","parent":"UrlCodec","url":"web.html#method-UrlCodec-hexDigit","desc":""},
  {"name":"decodeComponent","kind":"method","module":"web","parent":"UrlCodec","url":"web.html#method-UrlCodec-decodeComponent","desc":""},
  {"name":"Context","kind":"class","module":"web","parent":null,"url":"web.html#class-Context","desc":"HTTP execution context encapsulating the incoming client request and outgoing response.\n\n`Context` provides ergonomic he"},
  {"name":"param","kind":"method","module":"web","parent":"Context","url":"web.html#method-Context-param","desc":"Retrieves the extracted value of a named URL path parameter."},
  {"name":"query","kind":"method","module":"web","parent":"Context","url":"web.html#method-Context-query","desc":"Retrieves the value of a parsed URL query parameter."},
  {"name":"header","kind":"method","module":"web","parent":"Context","url":"web.html#method-Context-header","desc":"Looks up an HTTP header on the incoming client request in a case-insensitive manner."},
  {"name":"body","kind":"method","module":"web","parent":"Context","url":"web.html#method-Context-body","desc":"Retrieves the raw UTF-8 string payload of the incoming HTTP request body."},
  {"name":"status","kind":"method","module":"web","parent":"Context","url":"web.html#method-Context-status","desc":"Sets the HTTP status code and standard status text on the outgoing response."},
  {"name":"setHeader","kind":"method","module":"web","parent":"Context","url":"web.html#method-Context-setHeader","desc":"Appends or updates a response header in the outgoing HTTP response."},
  {"name":"text","kind":"method","module":"web","parent":"Context","url":"web.html#method-Context-text","desc":"Responds with a plain text payload and sets `Content-Type: text/plain`."},
  {"name":"json","kind":"method","module":"web","parent":"Context","url":"web.html#method-Context-json","desc":"Responds with an application/json payload, automatically calculating `Content-Length`."},
  {"name":"html","kind":"method","module":"web","parent":"Context","url":"web.html#method-Context-html","desc":"Responds with an HTML payload and sets `Content-Type: text/html; charset=utf-8`."},
  {"name":"noContent","kind":"method","module":"web","parent":"Context","url":"web.html#method-Context-noContent","desc":"Commits an HTTP 204 No Content response with an empty body."},
  {"name":"badRequest","kind":"method","module":"web","parent":"Context","url":"web.html#method-Context-badRequest","desc":"Sends an HTTP 400 Bad Request error response with a descriptive text message."},
  {"name":"notFound","kind":"method","module":"web","parent":"Context","url":"web.html#method-Context-notFound","desc":"Sends an HTTP 404 Not Found error response with a descriptive text message."},
  {"name":"sse","kind":"method","module":"web","parent":"Context","url":"web.html#method-Context-sse","desc":"Configures the response headers for Server-Sent Events (SSE) streaming (`text/event-stream`)."},
  {"name":"event","kind":"method","module":"web","parent":"Context","url":"web.html#method-Context-event","desc":"Appends a structured Server-Sent Event (SSE) message chunk to the stream."},
  {"name":"WebSocket","kind":"class","module":"web","parent":null,"url":"web.html#class-WebSocket","desc":"Full-duplex RFC 6455 compliant WebSocket connection over TCP stream.\n\nSupports server and client frame masking, unmaskin"},
  {"name":"computeAcceptKey","kind":"method","module":"web","parent":"WebSocket","url":"web.html#method-WebSocket-computeAcceptKey","desc":"Computes the RFC 6455 `Sec-WebSocket-Accept` verification key from client nonce."},
  {"name":"send","kind":"method","module":"web","parent":"WebSocket","url":"web.html#method-WebSocket-send","desc":"Transmits an unmasked text frame from server to client."},
  {"name":"sendAsClient","kind":"method","module":"web","parent":"WebSocket","url":"web.html#method-WebSocket-sendAsClient","desc":"Transmits a masked RFC 6455 text frame from client to server with 4-byte random XOR mask."},
  {"name":"read","kind":"method","module":"web","parent":"WebSocket","url":"web.html#method-WebSocket-read","desc":"Blocks until it reads and decodes the next incoming text message from the stream."},
  {"name":"readMessage","kind":"method","module":"web","parent":"WebSocket","url":"web.html#method-WebSocket-readMessage","desc":"Reads an incoming text message from the connection (alias to `read()`)."},
  {"name":"receive","kind":"method","module":"web","parent":"WebSocket","url":"web.html#method-WebSocket-receive","desc":"Reads the next incoming message directly from the connection."},
  {"name":"close","kind":"method","module":"web","parent":"WebSocket","url":"web.html#method-WebSocket-close","desc":"Gracefully closes the WebSocket connection and releases underlying socket descriptors."},
  {"name":"WebSocketHub","kind":"class","module":"web","parent":null,"url":"web.html#class-WebSocketHub","desc":"Central registry and broadcast hub for active WebSocket connections.\n\nFacilitates group message fan-out, connection life"},
  {"name":"register","kind":"method","module":"web","parent":"WebSocketHub","url":"web.html#method-WebSocketHub-register","desc":"Registers an active WebSocket connection into the hub."},
  {"name":"unregister","kind":"method","module":"web","parent":"WebSocketHub","url":"web.html#method-WebSocketHub-unregister","desc":"Unregisters and detaches a disconnected WebSocket from the hub."},
  {"name":"broadcast","kind":"method","module":"web","parent":"WebSocketHub","url":"web.html#method-WebSocketHub-broadcast","desc":"Broadcasts a text message payload to all currently open registered client connections."},
  {"name":"count","kind":"method","module":"web","parent":"WebSocketHub","url":"web.html#method-WebSocketHub-count","desc":"Returns the current count of registered active WebSocket connections."},
  {"name":"Route","kind":"class","module":"web","parent":null,"url":"web.html#class-Route","desc":"Routing entry binding an HTTP verb, path pattern, handler closure, and OpenAPI metadata.\n\nSupports fluent builder chaini"},
  {"name":"with","kind":"method","module":"web","parent":"Route","url":"web.html#method-Route-with","desc":"Attaches a route-specific middleware interceptor to this route."},
  {"name":"tag","kind":"method","module":"web","parent":"Route","url":"web.html#method-Route-tag","desc":"Categorizes this route under a specific OpenAPI tag."},
  {"name":"summary","kind":"method","module":"web","parent":"Route","url":"web.html#method-Route-summary","desc":"Defines the short summary displayed in Swagger UI and OpenAPI documentation."},
  {"name":"description","kind":"method","module":"web","parent":"Route","url":"web.html#method-Route-description","desc":"Defines the detailed documentation description for this endpoint."},
  {"name":"request","kind":"method","module":"web","parent":"Route","url":"web.html#method-Route-request","desc":"Declares the data model schema expected in the request body for OpenAPI generation."},
  {"name":"body","kind":"method","module":"web","parent":"Route","url":"web.html#method-Route-body","desc":"Declares the request payload schema (alias to `request()`)."},
  {"name":"response","kind":"method","module":"web","parent":"Route","url":"web.html#method-Route-response","desc":"Documents a typed response status code, schema, and description for OpenAPI."},
  {"name":"responseSimple","kind":"method","module":"web","parent":"Route","url":"web.html#method-Route-responseSimple","desc":"Documents a simple response status code and description without an explicit schema body."},
  {"name":"Router","kind":"class","module":"web","parent":null,"url":"web.html#class-Router","desc":"Radix Trie based high-throughput URL pattern matcher and dispatcher.\n\nSupports exact path matching, named wildcard param"},
  {"name":"addRoute","kind":"method","module":"web","parent":"Router","url":"web.html#method-Router-addRoute","desc":"Adds a new route entry to the router table."},
  {"name":"match","kind":"method","module":"web","parent":"Router","url":"web.html#method-Router-match","desc":"Resolves an incoming HTTP method and request path against the registered routing table.\n\nExtracts se"},
  {"name":"matchDirect","kind":"method","module":"web","parent":"Router","url":"web.html#method-Router-matchDirect","desc":"Zero-allocation segment matching: compares pre-tokenized route segments\nagainst slices of reqPath wi"},
  {"name":"matchPreparsed","kind":"method","module":"web","parent":"Router","url":"web.html#method-Router-matchPreparsed","desc":"Optimized segment matching using pre-tokenized route segments."},
  {"name":"matchSegments","kind":"method","module":"web","parent":"Router","url":"web.html#method-Router-matchSegments","desc":"Matches a pattern with parameterized segments against an incoming concrete URL path."},
  {"name":"OpenApiGenerator","kind":"class","module":"web","parent":null,"url":"web.html#class-OpenApiGenerator","desc":"Dynamic OpenAPI 3.0.3 specification generator from declared Syntra routes.\n\nAutomatically compiles paths, verbs, paramet"},
  {"name":"generate","kind":"method","module":"web","parent":"OpenApiGenerator","url":"web.html#method-OpenApiGenerator-generate","desc":"Compiles an OpenAPI 3.0.3 JSON document from the routes and schemas configured in `app`."},
  {"name":"SwaggerUi","kind":"class","module":"web","parent":null,"url":"web.html#class-SwaggerUi","desc":"Embedded zero-dependency Swagger UI bundle generator.\n\nRenders an interactive single-page API playground connected to th"},
  {"name":"generate","kind":"method","module":"web","parent":"SwaggerUi","url":"web.html#method-SwaggerUi-generate","desc":"Generates standalone HTML document serving Swagger UI connected to `openApiPath`."},
  {"name":"App","kind":"class","module":"web","parent":null,"url":"web.html#class-App","desc":"High-level web application and server container.\n\nProvides expressive route registration (`get`, `post`, `put`, `delete`"},
  {"name":"use","kind":"method","module":"web","parent":"App","url":"web.html#method-App-use","desc":"Registers a global middleware handler executed for all incoming HTTP requests."},
  {"name":"enableOpenApi","kind":"method","module":"web","parent":"App","url":"web.html#method-App-enableOpenApi","desc":"Enables the OpenAPI 3.0 JSON specification endpoint at the designated route path."},
  {"name":"enableSwagger","kind":"method","module":"web","parent":"App","url":"web.html#method-App-enableSwagger","desc":"Enables the embedded Swagger UI interactive API documentation playground.\n\nAutomatically enables the"},
  {"name":"get","kind":"method","module":"web","parent":"App","url":"web.html#method-App-get","desc":"Registers an HTTP GET route handler."},
  {"name":"post","kind":"method","module":"web","parent":"App","url":"web.html#method-App-post","desc":"Registers an HTTP POST route handler."},
  {"name":"put","kind":"method","module":"web","parent":"App","url":"web.html#method-App-put","desc":"Registers an HTTP PUT route handler."},
  {"name":"patch","kind":"method","module":"web","parent":"App","url":"web.html#method-App-patch","desc":"Registers an HTTP PATCH route handler."},
  {"name":"delete","kind":"method","module":"web","parent":"App","url":"web.html#method-App-delete","desc":"Registers an HTTP DELETE route handler."},
  {"name":"options","kind":"method","module":"web","parent":"App","url":"web.html#method-App-options","desc":"Registers an HTTP OPTIONS route handler."},
  {"name":"all","kind":"method","module":"web","parent":"App","url":"web.html#method-App-all","desc":"Registers a route handler matching ANY HTTP verb."},
  {"name":"ws","kind":"method","module":"web","parent":"App","url":"web.html#method-App-ws","desc":"Registers a full-duplex WebSocket connection upgrade handler at the specified path."},
  {"name":"handleWebSocketUpgrade","kind":"method","module":"web","parent":"App","url":"web.html#method-App-handleWebSocketUpgrade","desc":"Negotiates an RFC 6455 WebSocket handshake upgrade from an incoming HTTP request."},
  {"name":"handleRequest","kind":"method","module":"web","parent":"App","url":"web.html#method-App-handleRequest","desc":"Dispatches an incoming HTTP request through routing, middlewares, and returns the response."},
  {"name":"serveClient","kind":"method","module":"web","parent":"App","url":"web.html#method-App-serveClient","desc":"Reads and dispatches a single HTTP/1.x or WebSocket client stream with bounded\nO(N) header and Conte"},
  {"name":"listen","kind":"method","module":"web","parent":"App","url":"web.html#method-App-listen","desc":"Binds the HTTP server to a TCP port and enters the request listener loop."}
];

document.addEventListener('DOMContentLoaded', () => {
    initTheme();
    initSearch();
    initMobileNav();
});

function initTheme() {
    const savedTheme = localStorage.getItem('syntra-doc-theme') || 
        (window.matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light');
    setTheme(savedTheme);

    const toggle = document.getElementById('themeToggle');
    if (toggle) {
        toggle.addEventListener('click', () => {
            const current = document.documentElement.getAttribute('data-theme') || 'light';
            const next = current === 'dark' ? 'light' : 'dark';
            setTheme(next);
        });
    }
}

function setTheme(theme) {
    document.documentElement.setAttribute('data-theme', theme);
    localStorage.setItem('syntra-doc-theme', theme);
    const toggle = document.getElementById('themeToggle');
    if (toggle) {
        toggle.textContent = theme === 'dark' ? '☀️' : '🌙';
    }
}

function initMobileNav() {
    const toggle = document.getElementById('mobileToggle');
    const sidebar = document.getElementById('sidebar');
    if (toggle && sidebar) {
        toggle.addEventListener('click', () => {
            sidebar.classList.toggle('open');
        });
    }
}

function initSearch() {
    const input = document.getElementById('searchInput');
    const dropdown = document.getElementById('searchResults');
    if (!input || !dropdown) return;

    let selectedIndex = -1;
    let currentResults = [];

    // Global keyboard shortcut '/' to focus search
    window.addEventListener('keydown', (e) => {
        if (e.key === '/' && document.activeElement !== input) {
            e.preventDefault();
            input.focus();
            input.select();
        }
    });

    input.addEventListener('input', () => {
        const query = input.value.trim().toLowerCase();
        if (query.length < 1) {
            dropdown.classList.add('hidden');
            dropdown.replaceChildren();
            selectedIndex = -1;
            return;
        }

        currentResults = SEARCH_INDEX.filter(item => {
            const nameMatch = item.name.toLowerCase().includes(query);
            const parentMatch = item.parent && item.parent.toLowerCase().includes(query);
            const modMatch = item.module.toLowerCase().includes(query);
            const descMatch = item.desc && item.desc.toLowerCase().includes(query);
            return nameMatch || parentMatch || modMatch || descMatch;
        }).slice(0, 15);

        if (currentResults.length === 0) {
            const empty = document.createElement('div');
            empty.className = 'search-empty';
            empty.textContent = 'No matching symbols found.';
            dropdown.replaceChildren(empty);
            dropdown.classList.remove('hidden');
            selectedIndex = -1;
            return;
        }

        selectedIndex = 0;
        renderSearchResults(dropdown, currentResults, selectedIndex);
        dropdown.classList.remove('hidden');
    });

    input.addEventListener('keydown', (e) => {
        if (dropdown.classList.contains('hidden') || currentResults.length === 0) return;

        if (e.key === 'ArrowDown') {
            e.preventDefault();
            selectedIndex = (selectedIndex + 1) % currentResults.length;
            highlightSelected(dropdown, selectedIndex);
        } else if (e.key === 'ArrowUp') {
            e.preventDefault();
            selectedIndex = (selectedIndex - 1 + currentResults.length) % currentResults.length;
            highlightSelected(dropdown, selectedIndex);
        } else if (e.key === 'Enter') {
            e.preventDefault();
            if (selectedIndex >= 0 && selectedIndex < currentResults.length) {
                try {
                    const target = new URL(currentResults[selectedIndex].url, window.location.href);
                    if (target.protocol === window.location.protocol && target.origin === window.location.origin) {
                        window.location.assign(target.href);
                    }
                } catch (_) {}
            }
        } else if (e.key === 'Escape') {
            dropdown.classList.add('hidden');
            input.blur();
        }
    });

    // Click outside to dismiss
    document.addEventListener('click', (e) => {
        if (!e.target.closest('.search-container')) {
            dropdown.classList.add('hidden');
        }
    });
}

function renderSearchResults(dropdown, results, selectedIdx) {
    const nodes = [];
    results.forEach((item, idx) => {
        let target;
        try {
            target = new URL(item.url, window.location.href);
        } catch (_) {
            return;
        }
        if (target.protocol !== window.location.protocol || target.origin !== window.location.origin) return;

        const link = document.createElement('a');
        link.href = target.href;
        link.className = 'search-item';
        if (idx === selectedIdx) link.classList.add('selected');

        const header = document.createElement('div');
        header.className = 'search-item-header';
        const title = document.createElement('span');
        title.className = 'search-item-title';
        title.textContent = `${item.parent ? `${item.parent}.` : ''}${item.name}`;
        const meta = document.createElement('span');
        meta.className = 'search-item-meta';
        const kind = document.createElement('span');
        kind.className = 'kind-tag';
        const allowedKinds = new Set(['module', 'namespace', 'function', 'class', 'method', 'interface']);
        if (allowedKinds.has(item.kind)) kind.classList.add(item.kind);
        kind.textContent = String(item.kind || 'symbol');
        meta.append(kind, document.createTextNode(` in ${String(item.module || '')}`));
        header.append(title, meta);
        link.appendChild(header);

        if (item.desc) {
            const description = document.createElement('div');
            description.className = 'search-item-desc';
            description.textContent = String(item.desc);
            link.appendChild(description);
        }
        nodes.push(link);
    });
    dropdown.replaceChildren(...nodes);
}

function highlightSelected(dropdown, selectedIdx) {
    const items = dropdown.querySelectorAll('.search-item');
    items.forEach((el, idx) => {
        if (idx === selectedIdx) {
            el.classList.add('selected');
            el.scrollIntoView({ block: 'nearest' });
        } else {
            el.classList.remove('selected');
        }
    });
}

function copySnippet(btn) {
    const pre = btn.closest('.code-card').querySelector('pre code');
    if (!pre) return;
    navigator.clipboard.writeText(pre.innerText).then(() => {
        const orig = btn.textContent;
        btn.textContent = '✓ Copied';
        setTimeout(() => { btn.textContent = orig; }, 1800);
    }).catch(() => {
        btn.textContent = 'Error';
    });
}
