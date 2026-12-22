// simhid: hardware buttons and touches for one simulator device, sent the way
// Simulator.app sends them (SimulatorKit's Indigo HID client over
// CoreSimulator), with no Simulator.app, window or desktop input involved.
//
//   simhid <udid> button lock|home|side
//   simhid <udid> tap X Y [SECONDS]          X, Y as fractions of the screen (0..1)
//   simhid <udid> swipe X1 Y1 X2 Y2 [SECONDS]
//   simhid <udid> dump X Y                   hex of the touch-down message
//
// Private API (Xcode's SimulatorKit, CoreSimulator): good for the preview's
// own simulator and nothing else.
#import <AppKit/AppKit.h>
#import <dlfcn.h>
#import <mach/mach_time.h>
#import <malloc/malloc.h>
#import <objc/message.h>

static void *(*message_for_button)(int source, int direction, int target);
static void *(*message_for_mouse)(CGPoint *location, CGPoint *previous, int target, int type, BOOL flag);

static id client;

static void send_message(void *message) {
	if (!message) {
		fprintf(stderr, "simhid: no message\n");
		exit(1);
	}
	dispatch_semaphore_t done = dispatch_semaphore_create(0);
	void (^completion)(NSError *) = ^(NSError *error) {
		if (error) fprintf(stderr, "simhid: send: %s\n", error.description.UTF8String);
		dispatch_semaphore_signal(done);
	};
	((void (*)(id, SEL, void *, BOOL, dispatch_queue_t, id))objc_msgSend)(
		client, NSSelectorFromString(@"sendWithMessage:freeWhenDone:completionQueue:completion:"), message, YES,
		dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), completion);
	dispatch_semaphore_wait(done, dispatch_time(DISPATCH_TIME_NOW, 5 * NSEC_PER_SEC));
}

static void touch(double x, double y, int type) {
	// The message holds two 0xa0-byte payloads from 0x20; each has the touch's
	// x and y as fractions of the screen 0x1c and 0x24 into it. Xcode 27's
	// constructor derives them from more arguments than this passes, so they
	// are written here.
	CGPoint point = CGPointMake(x, y);
	unsigned char *message = message_for_mouse(&point, NULL, 0x32, type, NO);
	if (!message || malloc_size(message) < 0xec) {
		fprintf(stderr, "simhid: unexpected touch message\n");
		exit(1);
	}
	for (size_t payload = 0x20; payload <= 0xc0; payload += 0xa0) {
		memcpy(message + payload + 0x1c, &x, sizeof x);
		memcpy(message + payload + 0x24, &y, sizeof y);
	}
	send_message(message);
}

int main(int argc, char **argv) {
	@autoreleasepool {
		if (argc < 3) {
			fprintf(stderr, "usage: simhid <udid> button NAME | tap X Y [SECONDS] | swipe X1 Y1 X2 Y2 [SECONDS]\n");
			return 2;
		}
		NSString *developer = @(getenv("DEVELOPER_DIR") ?: "/Applications/Xcode.app/Contents/Developer");
		if (!dlopen("/Library/Developer/PrivateFrameworks/CoreSimulator.framework/CoreSimulator", RTLD_NOW)) {
			fprintf(stderr, "simhid: %s\n", dlerror());
			return 1;
		}
		NSString *kit = [developer stringByAppendingPathComponent:@"../SharedFrameworks/SimulatorKit.framework/SimulatorKit"];
		void *handle = dlopen(kit.fileSystemRepresentation, RTLD_NOW);
		if (!handle) {
			fprintf(stderr, "simhid: %s\n", dlerror());
			return 1;
		}
		message_for_button = dlsym(handle, "IndigoHIDMessageForButton");
		message_for_mouse = dlsym(handle, "IndigoHIDMessageForMouseNSEvent");

		NSError *error = nil;
		id context = ((id (*)(id, SEL, id, NSError **))objc_msgSend)(
			NSClassFromString(@"SimServiceContext"), NSSelectorFromString(@"sharedServiceContextForDeveloperDir:error:"),
			developer, &error);
		id set = ((id (*)(id, SEL, NSError **))objc_msgSend)(context, NSSelectorFromString(@"defaultDeviceSetWithError:"), &error);
		id device = nil;
		for (id candidate in [set valueForKey:@"devices"]) {
			if ([[[candidate valueForKey:@"UDID"] UUIDString] isEqual:@(argv[1])]) device = candidate;
		}
		if (!device) {
			fprintf(stderr, "simhid: no device %s (%s)\n", argv[1], error.description.UTF8String);
			return 1;
		}
		client = ((id (*)(id, SEL, id, NSError **))objc_msgSend)(
			[NSClassFromString(@"SimulatorKit.SimDeviceLegacyHIDClient") alloc],
			NSSelectorFromString(@"initWithDevice:error:"), device, &error);
		if (!client) {
			fprintf(stderr, "simhid: HID client: %s\n", error.description.UTF8String);
			return 1;
		}

		NSString *command = @(argv[2]);
		if ([command isEqual:@"button"] && argc >= 4) {
			NSDictionary *sources = @{@"home": @0x0, @"lock": @0x1, @"side": @0xbb8};
			NSNumber *source = sources[@(argv[3])];
			if (!source) return 2;
			send_message(message_for_button(source.intValue, 1, 0x33));
			usleep(100000);
			send_message(message_for_button(source.intValue, 2, 0x33));
		} else if ([command isEqual:@"tap"] && argc >= 5) {
			double x = atof(argv[3]), y = atof(argv[4]), hold = argc > 5 ? atof(argv[5]) : 0.08;
			touch(x, y, NSEventTypeLeftMouseDown);
			usleep((useconds_t)(hold * 1e6));
			touch(x, y, NSEventTypeLeftMouseUp);
		} else if ([command isEqual:@"swipe"] && argc >= 7) {
			double x1 = atof(argv[3]), y1 = atof(argv[4]), x2 = atof(argv[5]), y2 = atof(argv[6]);
			double seconds = argc > 7 ? atof(argv[7]) : 0.3;
			int steps = 20;
			touch(x1, y1, NSEventTypeLeftMouseDown);
			for (int i = 1; i <= steps; i++) {
				usleep((useconds_t)(seconds * 1e6 / steps));
				// A moved finger is another "down"; the constructor returns
				// nothing for NSEventTypeLeftMouseDragged.
				touch(x1 + (x2 - x1) * i / steps, y1 + (y2 - y1) * i / steps, NSEventTypeLeftMouseDown);
			}
			usleep(30000);
			touch(x2, y2, NSEventTypeLeftMouseUp);
		} else if ([command isEqual:@"dump"] && argc >= 5) {
			CGPoint point = CGPointMake(atof(argv[3]), atof(argv[4]));
			unsigned char *message = message_for_mouse(&point, NULL, 0x32, NSEventTypeLeftMouseDown, NO);
			size_t size = malloc_size(message);
			printf("size %zu\n", size);
			for (size_t i = 0; i < size; i++) printf("%02x%s", message[i], i % 16 == 15 ? "\n" : " ");
			printf("\n");
		} else {
			return 2;
		}
		usleep(100000);
	}
	return 0;
}
